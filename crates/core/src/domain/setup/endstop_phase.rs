//! The endstop phase helper: home several times, read the phase each stepper's endstop triggered at, keep it for the
//! chosen steppers (`docs/Endstop_Phase.md` l.40-72).

use super::actions::{ActionId, StepDetail, StepNote, action, subject_action};
use super::catalog::{HelperId, StepId};
use super::results::{ResultKey, SetupResults, StepResult};
use crate::commands::SetupEffect;
use crate::sources::PrinterStatus;
use crate::sources::klipper::Setup;
use crate::sources::klipper::commands::{ENDSTOP_PHASE_CALIBRATE, parameter_value};

/// `%s: trigger_phase=%d/%d (range %d to %d)` for each stepper (`endstop_phase.py` l.205-208).
const PHASE_MARK: &str = ": trigger_phase=";
const RANGE_START: &str = " (range ";
const RANGE_MIDDLE: &str = " to ";
/// Klipper has no phase yet (`endstop_phase.py` l.210-213).
const NO_STEPPERS: &str = "No steppers found.";
/// The value with a stepper's range is named after the stepper with this behind.
pub const RANGE_SUFFIX: &str = " range";
const STEPPER_PARAMETER: &str = "STEPPER=";

pub(super) fn phase_detail(
    setup: &Setup,
    status: &PrinterStatus,
    step: StepId,
    results: &SetupResults,
    detail: &mut StepDetail,
) {
    let report = results.get(&ResultKey { helper: HelperId::EndstopPhase, step: StepId::PhaseReport, target: None });
    match step {
        StepId::Home => detail.notes.push(StepNote::PhaseHomeOften),
        StepId::PhaseReport => {
            let script = ENDSTOP_PHASE_CALIBRATE.to_owned();
            detail.actions.push(action(ActionId::PhaseReport, script, SetupEffect::Quiet, false, status));
            detail.notes.push(StepNote::PhaseHomeOften);
            if report.is_some_and(|report| report.values.is_empty()) {
                detail.notes.push(StepNote::PhaseNoStats);
            }
        }
        StepId::PhaseCalibrate => {
            // Only what SAVE_CONFIG will keep; Klipper checks that it has statistics (l.176-179).
            for stepper in report.map(reported_steppers).unwrap_or_default() {
                let script = format!("{ENDSTOP_PHASE_CALIBRATE} {STEPPER_PARAMETER}{}", parameter_value(stepper));
                detail.actions.push(subject_action(
                    ActionId::PhaseCalibrate,
                    stepper,
                    script,
                    SetupEffect::Quiet,
                    status,
                ));
            }
            match report {
                None => detail.notes.push(StepNote::PhaseReportFirst),
                Some(report) if report.values.is_empty() => detail.notes.push(StepNote::PhaseNoStats),
                Some(_) => {}
            }
        }
        StepId::SaveConfig => detail.notes.push(StepNote::PhaseSaveDropsOptions),
        _ => {}
    }
    if setup.z_homes_by_probe && matches!(step, StepId::Home | StepId::PhaseReport | StepId::PhaseCalibrate) {
        detail.notes.push(StepNote::PhaseNotWithProbeEndstop);
    }
}

fn reported_steppers(report: &StepResult) -> Vec<&str> {
    report.values.iter().map(|(name, _)| name.as_str()).filter(|name| !name.ends_with(RANGE_SUFFIX)).collect()
}

/// The report of `ENDSTOP_PHASE_CALIBRATE` without a stepper: each stepper's phase as `<phase>/<phases>` and its
/// range as `<low>-<high>`; none if Klipper has none yet. With a stepper it keeps that one for `SAVE_CONFIG`, which
/// the pending sections tell.
pub(super) fn phase_result(script: &str, lines: &[&str], now: i64) -> Option<(ResultKey, StepResult)> {
    if script.to_ascii_uppercase().contains(STEPPER_PARAMETER) {
        return None;
    }
    let mut values = Vec::new();
    for line in lines {
        let Some((stepper, rest)) = line.split_once(PHASE_MARK) else { continue };
        let Some((phase, range)) = rest.split_once(RANGE_START) else { continue };
        let Some((low, high)) = range.strip_suffix(')').and_then(|range| range.split_once(RANGE_MIDDLE)) else {
            continue;
        };
        values.push((stepper.to_owned(), phase.to_owned()));
        values.push((format!("{stepper}{RANGE_SUFFIX}"), format!("{low}-{high}")));
    }
    let none = lines.iter().any(|line| line.starts_with(NO_STEPPERS));
    let key = ResultKey { helper: HelperId::EndstopPhase, step: StepId::PhaseReport, target: None };
    (none || !values.is_empty()).then_some((key, StepResult { at: now, section: None, values }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Command;
    use crate::domain::setup::{action_key, find_action};

    const REPORT: [&str; 2] =
        ["stepper_z: trigger_phase=7/64 (range 6 to 8)", "stepper_z1: trigger_phase=12/64 (range 11 to 13)"];

    fn detail(setup: &Setup, step: StepId, results: &SetupResults) -> StepDetail {
        let mut detail = StepDetail::default();
        phase_detail(setup, &PrinterStatus::default(), step, results, &mut detail);
        detail
    }

    #[test]
    fn the_report_gives_each_steppers_phase_and_range() {
        let (key, result) = phase_result(ENDSTOP_PHASE_CALIBRATE, &REPORT, 4).unwrap();
        assert_eq!(key.step, StepId::PhaseReport);
        assert_eq!(result.values[0], ("stepper_z".to_owned(), "7/64".to_owned()));
        assert_eq!(result.values[1], ("stepper_z range".to_owned(), "6-8".to_owned()));
        let (_, none) =
            phase_result(ENDSTOP_PHASE_CALIBRATE, &["No steppers found. (Be sure to home at least once.)"], 4).unwrap();
        assert!(none.values.is_empty());
        assert!(phase_result("ENDSTOP_PHASE_CALIBRATE STEPPER=stepper_z", &REPORT[..1], 4).is_none());
    }

    #[test]
    fn each_reported_stepper_gets_a_button_to_keep_its_phase() {
        let setup = Setup::default();
        assert_eq!(
            detail(&setup, StepId::PhaseCalibrate, &SetupResults::default()).notes,
            [StepNote::PhaseReportFirst]
        );
        let (key, result) = phase_result(ENDSTOP_PHASE_CALIBRATE, &REPORT, 4).unwrap();
        let results = SetupResults([(key, result)].into());
        let detail = detail(&setup, StepId::PhaseCalibrate, &results);
        let keys: Vec<String> = detail.actions.iter().map(action_key).collect();
        assert_eq!(keys, ["phase_calibrate:stepper_z", "phase_calibrate:stepper_z1"]);
        let Command::SetupScript { script, effect } =
            &find_action(&detail, "phase_calibrate:stepper_z1").unwrap().command
        else {
            panic!()
        };
        assert_eq!((script.as_str(), *effect), ("ENDSTOP_PHASE_CALIBRATE STEPPER=stepper_z1", SetupEffect::Quiet));
        assert!(detail.notes.is_empty());
    }

    #[test]
    fn a_z_homing_on_the_probe_is_noted_and_saving_drops_the_sections_other_options() {
        let setup = Setup { z_homes_by_probe: true, ..Setup::default() };
        let home = detail(&setup, StepId::Home, &SetupResults::default());
        assert_eq!(home.notes, [StepNote::PhaseHomeOften, StepNote::PhaseNotWithProbeEndstop]);
        let save = detail(&setup, StepId::SaveConfig, &SetupResults::default());
        assert_eq!(save.notes, [StepNote::PhaseSaveDropsOptions]);
    }
}
