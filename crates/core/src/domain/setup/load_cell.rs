//! The load cell helper: diagnose the sensor, calibrate it with a known weight, and tap the load cell probe
//! (`docs/Load_Cell.md` l.13-60, l.247-268). The calibration waits in a mode Klipper reports only through the commands
//! it has then ([`crate::sources::klipper::CalibrationState::load_cell_calibrating`]).

use super::actions::{ActionId, InputId, InputKey, StepDetail, StepInput, StepInputs, StepNote, action};
use super::catalog::{Availability, HelperId, StepId};
use crate::commands::SetupEffect;
use crate::sources::PrinterStatus;
use crate::sources::klipper::commands::{self as klipper, LOAD_CELL_DIAGNOSTIC, LOAD_CELL_TEST_TAP};
use crate::sources::klipper::{is_load_cell_probe, load_cell_name};

/// `CALIBRATE GRAMS=` takes 50 to 25000 g (`load_cell.py` l.239).
const MIN_GRAMS: f64 = 50.0;
const MAX_GRAMS: f64 = 25000.0;
/// `LOAD_CELL=` of the diagnosis (`load_cell.py` l.61-84).
const LOAD_CELL_PARAMETER: &str = "LOAD_CELL=";

pub(super) fn load_cell_detail(
    status: &PrinterStatus,
    step: StepId,
    target: &str,
    inputs: &StepInputs,
    detail: &mut StepDetail,
) {
    if target.is_empty() {
        return;
    }
    let name = load_cell_name(target);
    match step {
        StepId::Diagnose => {
            let script = format!("{LOAD_CELL_DIAGNOSTIC} {LOAD_CELL_PARAMETER}{name}");
            detail.actions.push(action(ActionId::LoadCellDiagnose, script, SetupEffect::Heats, false, status));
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
        value: inputs.numbers.get(&key).copied(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Command;
    use crate::domain::setup::find_action;
    use crate::sources::klipper::{KlippyState, PrintState};
    use std::assert_matches;

    fn detail(status: &PrinterStatus, step: StepId, target: &str, inputs: &StepInputs) -> StepDetail {
        let mut detail = StepDetail::default();
        load_cell_detail(status, step, target, inputs, &mut detail);
        detail
    }

    fn script(detail: &StepDetail, key: &str) -> String {
        let Command::SetupScript { script, .. } = &find_action(detail, key).unwrap().command else { panic!() };
        script.clone()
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
        inputs.numbers.insert(key, 555.0);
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
        assert_matches!(find_action(&waiting, "load_cell_tare").unwrap().availability, Availability::Locked(_));
        assert_eq!(find_action(&waiting, "load_cell_abort").unwrap().availability, Availability::Ready);
        let diagnose = detail(&status, StepId::Diagnose, "load_cell", &StepInputs::default());
        assert_matches!(diagnose.actions[0].availability, Availability::Locked(_), "it holds G-code for 10 s");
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
}
