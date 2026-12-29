//! The Z height helper: the paper test, the first layer and the babystep that goes into the configuration.
//!
//! The Z zero comes from one place ([`Setup::z_reference`]), and the babystep goes there: `position_endstop` of a Z
//! endstop, `z_offset` of a probe that homes Z, the table or `tap_z_offset` of an Eddy probe. A probe beside a Z endstop
//! has a `z_offset` of its own, which the bed mesh needs (`docs/Bed_Mesh.md` l.11-15): a paper test of its own.

use super::actions::{ActionId, StepDetail, StepNote, command_action, offer_save_config};
use super::catalog::{Availability, Helper, HelperId, Step, StepId, can_apply_z_offset, offers_tap_offset};
use super::pending::{pending_steps, waiting_values};
use super::results::{ResultKey, SetupResults};
use crate::commands::Command;
use crate::sources::PrinterStatus;
use crate::sources::klipper::Setup;

pub(super) fn z_height_detail(
    setup: &Setup,
    status: &PrinterStatus,
    helper: &Helper,
    step: &Step,
    results: &SetupResults,
    detail: &mut StepDetail,
) {
    let send = |id, command| command_action(id, command, false, status);
    let paper_test_waits = paper_test_waits(setup, status, results);
    match step.id {
        StepId::PaperTest => detail.actions.push(send(ActionId::PaperTest, Command::CalibrateZ)),
        StepId::ProbePaperTest => detail.actions.push(send(ActionId::PaperTest, Command::ProbeCalibrate)),
        StepId::FirstLayer if paper_test_waits => detail.notes.push(StepNote::PaperTestNotSaved),
        StepId::ApplyOffset => {
            if offers_tap_offset(setup, status) {
                detail.actions.push(send(ActionId::ApplyToProbe, Command::ApplyZOffset));
                detail.actions.push(send(ActionId::ApplyToTap, Command::ApplyZOffsetToTap));
            } else {
                detail.actions.push(send(ActionId::ApplyOffset, Command::ApplyZOffset));
            }
            if !can_apply_z_offset(status) {
                for action in detail.actions.iter_mut().filter(|action| action.availability == Availability::Ready) {
                    action.availability = Availability::Blocked;
                }
            }
            if paper_test_waits {
                detail.notes.push(StepNote::ApplyReplacesPaperTest);
            }
        }
        _ => return,
    }
    offer_save_config(helper, step, status, detail);
}

/// Whether a height from the paper test waits for `SAVE_CONFIG`: Klipper still uses the old one, and applying a
/// babystep would write over it (`probe.py` l.124-138, `manual_probe.py` l.120-134).
fn paper_test_waits(setup: &Setup, status: &PrinterStatus, results: &SetupResults) -> bool {
    let key = ResultKey { helper: HelperId::ZHeight, step: StepId::PaperTest, target: None };
    !waiting_values(&pending_steps(setup, status), results, &key).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::setup::{StepInputs, StepResult, catalog, step_detail};
    use crate::sources::klipper::{KlippyState, PendingSection};

    fn probe_only() -> Setup {
        Setup { probe: true, ..Setup::default() }
    }

    fn probe_beside_endstop() -> Setup {
        let mut setup = probe_only();
        setup.calibration.z_endstop = true;
        setup
    }

    fn ready() -> PrinterStatus {
        PrinterStatus { klippy_state: KlippyState::Ready, ..PrinterStatus::default() }
    }

    fn waiting(section: &str, option: &str) -> PrinterStatus {
        let options = Some(vec![(option.to_owned(), "1.800".to_owned())]);
        let mut status = ready();
        status.calibration.pending = vec![PendingSection { section: section.into(), options }];
        status
    }

    fn detail(setup: &Setup, status: &PrinterStatus, id: StepId, results: &SetupResults) -> StepDetail {
        let helpers = catalog(setup, status);
        let helper = helpers.iter().find(|helper| helper.id == HelperId::ZHeight).unwrap();
        let step = helper.steps.iter().find(|step| step.id == id).unwrap();
        step_detail(setup, status, helper, step, "", &StepInputs::default(), results)
    }

    /// The G-code the first button of the step ends up sending.
    fn sent(setup: &Setup, id: StepId) -> Vec<Command> {
        let detail = detail(setup, &ready(), id, &SetupResults::default());
        let sources = crate::sources::Sources { klipper: setup.clone(), ..Default::default() };
        detail.actions[0].command.clone().resolve(&sources, &ready()).unwrap()
    }

    #[test]
    fn each_paper_test_calibrates_its_own_value() {
        assert_eq!(sent(&probe_only(), StepId::PaperTest), [Command::ProbeCalibrate], "z_offset");
        let both = probe_beside_endstop();
        assert_eq!(sent(&both, StepId::PaperTest), [Command::ZEndstopCalibrate], "position_endstop");
        assert_eq!(sent(&both, StepId::ProbePaperTest), [Command::ProbeCalibrate], "z_offset");
    }

    #[test]
    fn the_babystep_goes_where_the_z_zero_comes_from() {
        let mut status = ready();
        status.motion.homing_origin[2] = -0.05;
        let results = SetupResults::default();
        let apply = detail(&probe_beside_endstop(), &status, StepId::ApplyOffset, &results);
        assert_eq!(apply.actions[0].command, Command::ApplyZOffset);
        assert_eq!(apply.actions[0].availability, Availability::Ready);
        assert_eq!(
            detail(&probe_only(), &ready(), StepId::ApplyOffset, &results).actions[0].availability,
            Availability::Blocked
        );
    }

    #[test]
    fn a_waiting_paper_test_can_be_saved_at_its_step_and_warns_the_steps_after_it() {
        let status = waiting("probe", "z_offset");
        let results = SetupResults::default();
        let ids = |detail: &StepDetail| detail.actions.iter().map(|action| action.id).collect::<Vec<_>>();
        let paper = detail(&probe_only(), &status, StepId::PaperTest, &results);
        assert_eq!(ids(&paper), [ActionId::PaperTest, ActionId::SaveConfig]);
        assert_eq!(paper.notes, [StepNote::SaveToUse]);
        let first_layer = detail(&probe_only(), &status, StepId::FirstLayer, &results);
        assert_eq!(ids(&first_layer), [ActionId::SaveConfig]);
        assert_eq!(first_layer.notes, [StepNote::PaperTestNotSaved]);
        let apply = detail(&probe_only(), &status, StepId::ApplyOffset, &results);
        assert_eq!(apply.notes, [StepNote::ApplyReplacesPaperTest]);
    }

    #[test]
    fn an_applied_babystep_or_the_probe_beside_an_endstop_does_not_count_as_the_paper_test() {
        let mut results = SetupResults::default();
        let key = ResultKey { helper: HelperId::ZHeight, step: StepId::ApplyOffset, target: None };
        let values = vec![("z_offset".to_owned(), "1.800".to_owned())];
        results.0.insert(key, StepResult { at: 1, section: Some("probe".into()), values });
        let status = waiting("probe", "z_offset");
        assert!(!paper_test_waits(&probe_only(), &status, &results));
        assert!(!paper_test_waits(&probe_beside_endstop(), &status, &SetupResults::default()));
        assert!(paper_test_waits(
            &probe_beside_endstop(),
            &waiting("stepper_z", "position_endstop"),
            &SetupResults::default()
        ));
    }
}
