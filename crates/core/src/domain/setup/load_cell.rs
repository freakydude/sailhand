//! The load cell helper: diagnose the sensor, calibrate it with a known weight, and tap the load cell probe
//! (`docs/Load_Cell.md` l.13-60, l.247-268). The calibration waits in a mode Klipper reports only through the commands
//! it has then ([`crate::sources::klipper::CalibrationState::load_cell_calibrating`]).

use super::actions::{ActionId, InputId, InputKey, StepDetail, StepInput, StepInputs, StepNote, action};
use super::catalog::{Availability, HelperId, StepId};
use super::results::{ResultKey, SetupResults, StepResult};
use crate::commands::SetupEffect;
use crate::domain::macro_runs::{MacroRun, RunOutcome};
use crate::sources::PrinterStatus;
use crate::sources::klipper::commands::{self as klipper, LOAD_CELL_DIAGNOSTIC, LOAD_CELL_TEST_TAP};
use crate::sources::klipper::{is_load_cell_probe, load_cell_name, load_cell_section};

/// The values the steps keep and show.
pub const ERRORS_VALUE: &str = "errors";
pub const OVERFLOWS_VALUE: &str = "overflows";
pub const SAMPLES_VALUE: &str = "samples";
pub const MEASURED_RATE_VALUE: &str = "measured_samples_per_second";
pub const CONFIGURED_RATE_VALUE: &str = "configured_samples_per_second";
pub const GOOD_VALUE: &str = "good_samples";
pub const SATURATED_VALUE: &str = "saturated_samples";
pub const UNIQUE_VALUE: &str = "unique_values";
pub const RANGE_MIN_VALUE: &str = "range_min_percent";
pub const RANGE_MAX_VALUE: &str = "range_max_percent";
pub const CAPACITY_VALUE: &str = "range_of_capacity_percent";
pub const TAPS_VALUE: &str = "taps";
pub const TIMED_OUT_VALUE: &str = "timed_out";
/// The value of [`TIMED_OUT_VALUE`] when the time ran out.
pub const YES: &str = "yes";
const NO: &str = "no";

/// `CALIBRATE GRAMS=` takes 50 to 25000 g (`load_cell.py` l.239).
const MIN_GRAMS: f64 = 50.0;
const MAX_GRAMS: f64 = 25000.0;
/// A single value over the whole diagnosis points at the wiring (`docs/Load_Cell.md` l.36-37).
const WIRING_UNIQUE_VALUES: u64 = 1;
/// `LOAD_CELL=` of the diagnosis (`load_cell.py` l.61-84).
const LOAD_CELL_PARAMETER: &str = "LOAD_CELL=";
/// The answers of the test tap and its error (`load_cell_probe.py` l.646-650).
const TAP_DETECTED: &str = "Tap Detected!";
const TAP_COMPLETE: &str = "Test complete, ";
const TAP_TIMEOUT: &str = "Test timeout out";

pub(super) fn load_cell_detail(
    status: &PrinterStatus,
    step: StepId,
    target: &str,
    inputs: &StepInputs,
    results: &SetupResults,
    detail: &mut StepDetail,
) {
    if target.is_empty() {
        return;
    }
    let name = load_cell_name(target);
    let result = |step| results.get(&ResultKey { helper: HelperId::LoadCell, step, target: Some(target.to_owned()) });
    match step {
        StepId::Diagnose => {
            let script = format!("{LOAD_CELL_DIAGNOSTIC} {LOAD_CELL_PARAMETER}{name}");
            detail.actions.push(action(ActionId::LoadCellDiagnose, script, SetupEffect::Heats, false, status));
            if let Some(result) = result(StepId::Diagnose) {
                detail.notes.extend(diagnosis_notes(result));
            }
        }
        StepId::Calibrate => calibrate_detail(status, target, name, inputs, detail),
        StepId::TestTap if is_load_cell_probe(target) => {
            let tap = LOAD_CELL_TEST_TAP.to_owned();
            // The person taps the nozzle; it does not move Z (`docs/Load_Cell.md` l.255-261), so no hot nozzle.
            detail.actions.push(action(ActionId::TestTap, tap, SetupEffect::Heats, false, status));
        }
        _ => {}
    }
}

/// Start the calibration, or, while it waits, tare, the known weight, accept or abort (`load_cell.py` l.158-163).
/// Klipper runs one calibration at a time and does not say for which load cell (l.165-171).
fn calibrate_detail(status: &PrinterStatus, target: &str, name: &str, inputs: &StepInputs, detail: &mut StepDetail) {
    detail.notes.push(StepNote::LoadCellCalibrateSteps);
    if !status.calibration.load_cell_calibrating {
        let script = format!("{} {LOAD_CELL_PARAMETER}{name}", klipper::LOAD_CELL_CALIBRATE);
        detail.actions.push(action(ActionId::LoadCellCalibrate, script, SetupEffect::Heats, false, status));
        return;
    }
    let key = InputKey {
        helper: HelperId::LoadCell,
        step: StepId::Calibrate,
        target: Some(target.to_owned()),
        input: InputId::LoadGrams,
    };
    let input = StepInput {
        id: InputId::LoadGrams,
        value: inputs.0.get(&key).copied(),
        min: Some(MIN_GRAMS),
        max: Some(MAX_GRAMS),
    };
    let tare = klipper::LOAD_CELL_TARE.to_owned();
    detail.actions.push(action(ActionId::LoadCellTare, tare, SetupEffect::Heats, false, status));
    let grams = format!("{} GRAMS={}", klipper::LOAD_CELL_GRAMS, input.value.unwrap_or_default());
    let mut calibrate = action(ActionId::LoadCellGrams, grams, SetupEffect::Heats, false, status);
    if !input.is_valid() && calibrate.availability == Availability::Ready {
        calibrate.availability = Availability::NeedsInput;
    }
    detail.actions.push(calibrate);
    // Accepting takes the values at once (`load_cell.py` l.193-210); leaving the mode is always allowed.
    detail.actions.push(action(
        ActionId::LoadCellAccept,
        klipper::ACCEPT.to_owned(),
        SetupEffect::Heats,
        false,
        status,
    ));
    detail.actions.push(action(ActionId::LoadCellAbort, klipper::ABORT.to_owned(), SetupEffect::Quiet, false, status));
    detail.inputs.push(input);
}

/// The criteria of Klipper's guide that are clear: no saturated samples, more than one value
/// (`docs/Load_Cell.md` l.30-39).
fn diagnosis_notes(result: &StepResult) -> Vec<StepNote> {
    let count = |name: &str| result.value(name).and_then(|value| value.parse::<u64>().ok());
    let mut notes = Vec::new();
    if count(SATURATED_VALUE).is_some_and(|saturated| saturated > 0) {
        notes.push(StepNote::LoadCellSaturated);
    }
    if count(UNIQUE_VALUE) == Some(WIRING_UNIQUE_VALUES) {
        notes.push(StepNote::LoadCellWiring);
    }
    notes
}

/// The lines of `LOAD_CELL_DIAGNOSTIC` (`load_cell.py` l.110-147) for the load cell its `LOAD_CELL=` names.
pub(super) fn diagnosis_result(script: &str, lines: &[&str], now: i64) -> Option<(ResultKey, StepResult)> {
    let name = script.split_whitespace().find_map(|part| part.strip_prefix(LOAD_CELL_PARAMETER))?;
    let mut values = Vec::new();
    let mut push = |name: &str, value: &str| values.push((name.to_owned(), value.trim().to_owned()));
    for line in lines {
        if *line == "Sensor reported no errors" {
            push(ERRORS_VALUE, "0");
            push(OVERFLOWS_VALUE, "0");
        } else if let Some(rest) = line.strip_prefix("Sensor reported errors: ") {
            let (errors, overflows) = rest.split_once(" errors, ")?;
            push(ERRORS_VALUE, errors);
            push(OVERFLOWS_VALUE, overflows.strip_suffix(" overflows")?);
        } else if let Some(samples) = line.strip_prefix("Samples Collected: ") {
            push(SAMPLES_VALUE, samples);
        } else if let Some(rest) = line.strip_prefix("Measured samples per second: ") {
            let (measured, configured) = rest.split_once(", configured: ")?;
            push(MEASURED_RATE_VALUE, measured);
            push(CONFIGURED_RATE_VALUE, configured);
        } else if let Some(rest) = line.strip_prefix("Good samples: ") {
            let (good, rest) = rest.split_once(", Saturated samples: ")?;
            let (saturated, unique) = rest.split_once(", Unique values: ")?;
            push(GOOD_VALUE, good);
            push(SATURATED_VALUE, saturated);
            push(UNIQUE_VALUE, unique);
        } else if let Some(rest) = line.strip_prefix("Sample range: [") {
            let (low, high) = rest.strip_suffix("%]")?.split_once("% to ")?;
            push(RANGE_MIN_VALUE, low);
            push(RANGE_MAX_VALUE, high);
        } else if let Some(share) = line.strip_prefix("Sample range / sensor capacity: ") {
            push(CAPACITY_VALUE, share.strip_suffix('%')?);
        }
    }
    let key = ResultKey { helper: HelperId::LoadCell, step: StepId::Diagnose, target: Some(load_cell_section(name)) };
    values.iter().any(|(name, _)| name == GOOD_VALUE).then_some((key, StepResult { at: now, section: None, values }))
}

/// A test tap that ended: all taps detected, or the time ran out after some (`load_cell_probe.py` l.637-650).
pub(super) fn test_tap_result(run: &MacroRun, lines: &[&str], now: i64) -> Option<(ResultKey, StepResult)> {
    let (taps, timed_out) = match &run.outcome {
        RunOutcome::Done => {
            let rest = lines.iter().find_map(|line| line.strip_prefix(TAP_COMPLETE))?;
            (rest.split_whitespace().next()?.to_owned(), false)
        }
        RunOutcome::Failed(reason)
            if reason.contains(TAP_TIMEOUT) || lines.iter().any(|line| line.contains(TAP_TIMEOUT)) =>
        {
            (lines.iter().filter(|line| **line == TAP_DETECTED).count().to_string(), true)
        }
        _ => return None,
    };
    let values = vec![
        (TAPS_VALUE.to_owned(), taps),
        (TIMED_OUT_VALUE.to_owned(), (if timed_out { YES } else { NO }).to_owned()),
    ];
    let target = Some(load_cell_section("load_cell_probe"));
    let key = ResultKey { helper: HelperId::LoadCell, step: StepId::TestTap, target };
    Some((key, StepResult { at: now, section: None, values }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Command;
    use crate::domain::macro_runs::MacroRuns;
    use crate::domain::setup::find_action;
    use crate::sources::klipper::{KlippyState, PrintState};
    use crate::sources::moonraker_server::gcode_store::{ConsoleKind, ConsoleLine};

    /// The answer of `LOAD_CELL_DIAGNOSTIC` in the wording of `load_cell.py` l.110-147, numbers of `docs/Load_Cell.md`
    /// l.19-28.
    const DIAGNOSIS: [&str; 7] = [
        "Collecting load cell data for 10 seconds...",
        "Sensor reported no errors",
        "Samples Collected: 3211",
        "Measured samples per second: 332.0, configured: 333.0",
        "Good samples: 3211, Saturated samples: 0, Unique values: 900",
        "Sample range: [4.01% to 4.02%]",
        "Sample range / sensor capacity: 0.00524%",
    ];

    fn detail(status: &PrinterStatus, step: StepId, target: &str, inputs: &StepInputs) -> StepDetail {
        let mut detail = StepDetail::default();
        load_cell_detail(status, step, target, inputs, &SetupResults::default(), &mut detail);
        detail
    }

    fn script(detail: &StepDetail, key: &str) -> String {
        let Command::SetupScript { script, .. } = &find_action(detail, key).unwrap().command else { panic!() };
        script.clone()
    }

    #[test]
    fn the_diagnosis_reads_every_line_for_its_load_cell() {
        let (key, result) = diagnosis_result("LOAD_CELL_DIAGNOSTIC LOAD_CELL=scale", &DIAGNOSIS, 5).unwrap();
        assert_eq!(key.target.as_deref(), Some("load_cell scale"));
        let value = |name| result.value(name);
        assert_eq!((value(ERRORS_VALUE), value(SAMPLES_VALUE)), (Some("0"), Some("3211")));
        assert_eq!((value(MEASURED_RATE_VALUE), value(CONFIGURED_RATE_VALUE)), (Some("332.0"), Some("333.0")));
        assert_eq!((value(SATURATED_VALUE), value(UNIQUE_VALUE)), (Some("0"), Some("900")));
        assert_eq!((value(RANGE_MIN_VALUE), value(RANGE_MAX_VALUE)), (Some("4.01"), Some("4.02")));
        assert_eq!(value(CAPACITY_VALUE), Some("0.00524"));
        assert!(diagnosis_notes(&result).is_empty());

        let faulty = [
            "Sensor reported errors: 2 errors, 1 overflows",
            "Good samples: 0, Saturated samples: 12, Unique values: 1",
        ];
        let (_, result) = diagnosis_result("LOAD_CELL_DIAGNOSTIC LOAD_CELL=load_cell_probe", &faulty, 5).unwrap();
        assert_eq!((result.value(ERRORS_VALUE), result.value(OVERFLOWS_VALUE)), (Some("2"), Some("1")));
        assert_eq!(diagnosis_notes(&result), [StepNote::LoadCellSaturated, StepNote::LoadCellWiring]);
    }

    #[test]
    fn the_calibration_starts_by_name_and_offers_its_commands_while_it_waits() {
        let idle = detail(&PrinterStatus::default(), StepId::Calibrate, "load_cell scale", &StepInputs::default());
        assert_eq!(script(&idle, "load_cell_calibrate"), "LOAD_CELL_CALIBRATE LOAD_CELL=scale");
        assert_eq!(idle.actions.len(), 1);

        let mut status = PrinterStatus::default();
        status.calibration.load_cell_calibrating = true;
        let waiting = detail(&status, StepId::Calibrate, "load_cell", &StepInputs::default());
        let ids: Vec<ActionId> = waiting.actions.iter().map(|action| action.id).collect();
        assert_eq!(
            ids,
            [ActionId::LoadCellTare, ActionId::LoadCellGrams, ActionId::LoadCellAccept, ActionId::LoadCellAbort]
        );
        assert_eq!(find_action(&waiting, "load_cell_grams").unwrap().availability, Availability::NeedsInput);
        assert_eq!((waiting.inputs[0].min, waiting.inputs[0].max), (Some(50.0), Some(25000.0)));

        let mut inputs = StepInputs::default();
        let key = InputKey {
            helper: HelperId::LoadCell,
            step: StepId::Calibrate,
            target: Some("load_cell".into()),
            input: InputId::LoadGrams,
        };
        inputs.0.insert(key, 555.0);
        let entered = detail(&status, StepId::Calibrate, "load_cell", &inputs);
        assert_eq!(script(&entered, "load_cell_grams"), "CALIBRATE GRAMS=555");
        assert_eq!(find_action(&entered, "load_cell_grams").unwrap().availability, Availability::Ready);
    }

    #[test]
    fn a_print_locks_what_holds_klipper_but_not_abort() {
        let mut status = PrinterStatus { klippy_state: KlippyState::Ready, ..PrinterStatus::default() };
        status.job.state = PrintState::Printing;
        status.calibration.load_cell_calibrating = true;
        let waiting = detail(&status, StepId::Calibrate, "load_cell", &StepInputs::default());
        assert!(matches!(find_action(&waiting, "load_cell_tare").unwrap().availability, Availability::Locked(_)));
        assert_eq!(find_action(&waiting, "load_cell_abort").unwrap().availability, Availability::Ready);
        let diagnose = detail(&status, StepId::Diagnose, "load_cell", &StepInputs::default());
        assert!(matches!(diagnose.actions[0].availability, Availability::Locked(_)), "it holds G-code for 10 s");
    }

    #[test]
    fn only_the_load_cell_probe_taps() {
        let probe = detail(&PrinterStatus::default(), StepId::TestTap, "load_cell_probe", &StepInputs::default());
        assert_eq!(script(&probe, "test_tap"), "LOAD_CELL_TEST_TAP");
        assert!(probe.notes.is_empty(), "the nozzle is tapped by hand, not heated");
        assert!(
            detail(&PrinterStatus::default(), StepId::TestTap, "load_cell", &StepInputs::default()).actions.is_empty()
        );
    }

    fn run(lines: &[&str], error: Option<&str>) -> MacroRun {
        let mut runs = MacroRuns::default();
        runs.start(1, LOAD_CELL_TEST_TAP, 0.0);
        for line in lines {
            runs.add_line(&ConsoleLine { kind: ConsoleKind::Response, message: (*line).into(), time: 1.0 });
        }
        runs.finish(1, error.map(str::to_owned), 2.0);
        runs.last(LOAD_CELL_TEST_TAP).unwrap().clone()
    }

    #[test]
    fn the_test_tap_counts_its_taps_or_the_timeout() {
        let done =
            ["Tap the load cell 3 times:", TAP_DETECTED, TAP_DETECTED, TAP_DETECTED, "Test complete, 3 taps detected"];
        let (key, result) = test_tap_result(&run(&done, None), &done, 3).unwrap();
        assert_eq!(key.target.as_deref(), Some("load_cell_probe"));
        assert_eq!(result.values, [("taps".to_owned(), "3".to_owned()), ("timed_out".to_owned(), "no".to_owned())]);
        let partial = ["Tap the load cell 3 times:", TAP_DETECTED];
        let (_, result) = test_tap_result(&run(&partial, Some("Test timeout out")), &partial, 3).unwrap();
        assert_eq!(result.values, [("taps".to_owned(), "1".to_owned()), ("timed_out".to_owned(), "yes".to_owned())]);
        assert!(test_tap_result(&run(&partial, Some("Load Cell not calibrated")), &partial, 3).is_none());
    }
}
