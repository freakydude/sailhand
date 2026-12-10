//! The probe helper: its X/Y offset from a mark under it, worked out here, and its accuracy
//! (`docs/Probe_Calibrate.md` l.7-44, l.95-128). Neither leaves anything for `SAVE_CONFIG`: the offsets go into the
//! configuration by hand. The Z offset is the Z height helper's.

use super::actions::{ActionId, StepDetail, StepNote, action, command_action};
use super::catalog::{HelperId, StepId};
use super::results::{ResultKey, SetupResults, StepResult};
use crate::commands::{Command, SetupEffect};
use crate::sources::PrinterStatus;
use crate::sources::klipper::commands::{self as klipper, GET_POSITION, PROBE, PROBE_ACCURACY};
use crate::sources::klipper::{Axis, CentreOf, ProbeKind, Setup, moves};

/// The values the steps keep and show.
pub const PROBE_X_VALUE: &str = "probe_x";
pub const PROBE_Y_VALUE: &str = "probe_y";
pub const NOZZLE_X_VALUE: &str = "nozzle_x";
pub const NOZZLE_Y_VALUE: &str = "nozzle_y";
/// The options the offsets go into (`docs/Probe_Calibrate.md` l.40-44).
pub const X_OFFSET_VALUE: &str = "x_offset";
pub const Y_OFFSET_VALUE: &str = "y_offset";

/// Klipper does not lift after `PROBE` (`probe.py` l.399-403); before moving X/Y the nozzle goes up this far. The
/// guide moves at Z 15 (`docs/Probe_Calibrate.md` l.34); 10 mm above the probed height is assumed to clear the bed.
const LIFT_MM: f64 = 10.0;
/// The offsets as written into the configuration (assumed: the position is reported to 0.000001 mm, a thousandth
/// is far below what the mark shows).
const OFFSET_DECIMALS: usize = 3;
/// The positions as kept, as `GET_POSITION` reports them (`gcode_move.py` l.283-291).
const POSITION_DECIMALS: usize = 6;

pub(super) fn probe_detail(
    setup: &Setup,
    status: &PrinterStatus,
    step: StepId,
    results: &SetupResults,
    detail: &mut StepDetail,
) {
    let result = |step| results.get(&ResultKey { helper: HelperId::Probe, step, target: None });
    match step {
        StepId::ProbeOffset if setup.probe_kind.is_some_and(ProbeKind::has_xy_offset) => {
            offset_actions(setup, status, detail);
            detail.notes.push(StepNote::ProbeOffsetSteps);
            if let Some(offsets) = result(StepId::ProbeOffset).and_then(xy_offset) {
                detail.computed.extend(offsets);
                detail.notes.push(StepNote::ProbeOffsetByHand);
            }
        }
        StepId::ProbeAccuracy => {
            let accuracy = PROBE_ACCURACY.to_owned();
            detail.actions.push(action(ActionId::ProbeAccuracy, accuracy, SetupEffect::Moves, false, status));
            if setup.probe_kind == Some(ProbeKind::LoadCell) {
                detail.notes.push(StepNote::LoadCellNozzle);
            }
        }
        _ => {}
    }
}

/// Centre the nozzle, probe and read where the toolhead stands, lift Z before moving X/Y, read where the nozzle
/// stands over the mark (`docs/Probe_Calibrate.md` l.9-38).
fn offset_actions(setup: &Setup, status: &PrinterStatus, detail: &mut StepDetail) {
    let centre = Command::MoveToBedCentre { over: CentreOf::Nozzle };
    detail.actions.push(command_action(ActionId::CentreNozzle, centre, false, status));
    detail.actions.push(action(ActionId::ProbePoint, PROBE.to_owned(), SetupEffect::Moves, false, status));
    // Within the axis range like a jog; none at the top.
    let limits = moves::move_limits(setup, &status.motion);
    if let Some(lift) = moves::jog(&status.motion, Axis::Z, LIFT_MM, &limits) {
        detail.actions.push(action(ActionId::LiftZ, klipper::move_axes(&lift), SetupEffect::Moves, false, status));
    }
    detail.actions.push(action(ActionId::NozzleHere, GET_POSITION.to_owned(), SetupEffect::Quiet, false, status));
}

/// `x_offset = nozzle_x - probe_x`, `y_offset` the same (`docs/Probe_Calibrate.md` l.40-41); `None` until both
/// positions are read.
pub fn xy_offset(result: &StepResult) -> Option<Vec<(String, String)>> {
    let offset = |nozzle, probe| Some(result.number(nozzle)? - result.number(probe)?);
    let x = offset(NOZZLE_X_VALUE, PROBE_X_VALUE)?;
    let y = offset(NOZZLE_Y_VALUE, PROBE_Y_VALUE)?;
    let text = |value: f64| format!("{value:.OFFSET_DECIMALS$}");
    Some(vec![(X_OFFSET_VALUE.to_owned(), text(x)), (Y_OFFSET_VALUE.to_owned(), text(y))])
}

fn position(value: f64) -> String {
    format!("{value:.POSITION_DECIMALS$}")
}

fn offset_key() -> ResultKey {
    ResultKey { helper: HelperId::Probe, step: StepId::ProbeOffset, target: None }
}

/// After `PROBE`: X and Y of `toolhead.position`, where the toolhead stood when the probe triggered (`PROBE` does
/// not lift, `probe.py` l.399-403). A new point drops the nozzle's position read for the last one.
pub(super) fn probe_point_result((x, y): (f64, f64), now: i64) -> (ResultKey, StepResult) {
    let values = vec![(PROBE_X_VALUE.to_owned(), position(x)), (PROBE_Y_VALUE.to_owned(), position(y))];
    (offset_key(), StepResult { at: now, section: None, values })
}

/// After `GET_POSITION` with the nozzle over the mark: X and Y of `toolhead.position`, kept beside the probe's point.
pub(super) fn nozzle_result((x, y): (f64, f64), results: &SetupResults, now: i64) -> (ResultKey, StepResult) {
    let key = offset_key();
    let mut values: Vec<(String, String)> = results
        .get(&key)
        .map(|result| {
            let probed = |name: &str| [PROBE_X_VALUE, PROBE_Y_VALUE].contains(&name);
            result.values.iter().filter(|(name, _)| probed(name)).cloned().collect()
        })
        .unwrap_or_default();
    values.extend([(NOZZLE_X_VALUE.to_owned(), position(x)), (NOZZLE_Y_VALUE.to_owned(), position(y))]);
    (key, StepResult { at: now, section: None, values })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::setup::find_action;
    use crate::sources::klipper::{KlippyState, Motion, PrintState};

    fn setup(kind: ProbeKind) -> Setup {
        Setup { probe: true, probe_kind: Some(kind), ..Setup::default() }
    }

    fn homed_at(z: f64) -> PrinterStatus {
        let motion = Motion {
            position: [100.0, 100.0, z, 0.0],
            gcode_position: [100.0, 100.0, z, 0.0],
            axis_minimum: [0.0, 0.0, -2.0, 0.0],
            axis_maximum: [200.0, 200.0, 180.0, 0.0],
            ..Motion::default()
        };
        PrinterStatus { klippy_state: KlippyState::Ready, motion, ..PrinterStatus::default() }
    }

    fn detail(setup: &Setup, status: &PrinterStatus, step: StepId, results: &SetupResults) -> StepDetail {
        let mut detail = StepDetail::default();
        probe_detail(setup, status, step, results, &mut detail);
        detail
    }

    #[test]
    fn the_offset_is_the_nozzle_over_the_mark_minus_where_the_probe_triggered() {
        let (key, probed) = probe_point_result((46.5, 27.0), 10);
        assert_eq!(probed.value(PROBE_X_VALUE), Some("46.500000"));
        let results = SetupResults([(key.clone(), probed)].into());
        let (_, both) = nozzle_result((57.0, 30.0), &results, 20);
        assert_eq!(
            xy_offset(&both).unwrap(),
            [("x_offset".to_owned(), "10.500".to_owned()), ("y_offset".to_owned(), "3.000".to_owned())]
        );
        let results = SetupResults([(key, both)].into());
        let detail = detail(&setup(ProbeKind::BlTouch), &homed_at(5.0), StepId::ProbeOffset, &results);
        assert_eq!(detail.computed[0], ("x_offset".to_owned(), "10.500".to_owned()));
        assert_eq!(detail.notes, [StepNote::ProbeOffsetSteps, StepNote::ProbeOffsetByHand]);

        let (_, again) = probe_point_result((46.5, 27.0), 30);
        assert!(xy_offset(&again).is_none(), "a new point waits for the nozzle again");
    }

    #[test]
    fn the_offset_step_centres_probes_lifts_and_reads_the_nozzle() {
        let detail = detail(&setup(ProbeKind::Probe), &homed_at(2.0), StepId::ProbeOffset, &SetupResults::default());
        let ids: Vec<ActionId> = detail.actions.iter().map(|action| action.id).collect();
        assert_eq!(ids, [ActionId::CentreNozzle, ActionId::ProbePoint, ActionId::LiftZ, ActionId::NozzleHere]);
        let Command::SetupScript { script, .. } = &find_action(&detail, "probe_point").unwrap().command else {
            panic!()
        };
        assert_eq!(script, "PROBE");
        let Command::SetupScript { script, .. } = &find_action(&detail, "lift_z").unwrap().command else { panic!() };
        assert!(script.contains("G1 Z12 "), "{script}");
        let at_top =
            self::detail(&setup(ProbeKind::Probe), &homed_at(180.0), StepId::ProbeOffset, &SetupResults::default());
        assert!(find_action(&at_top, "lift_z").is_none());
        let effector = self::detail(
            &setup(ProbeKind::SmartEffector),
            &homed_at(2.0),
            StepId::ProbeOffset,
            &SetupResults::default(),
        );
        assert!(effector.actions.is_empty(), "the nozzle presses the effector itself");
    }

    #[test]
    fn a_print_locks_probing_and_lifting() {
        let mut status = homed_at(2.0);
        status.job.state = PrintState::Printing;
        let detail = detail(&setup(ProbeKind::Probe), &status, StepId::ProbeOffset, &SetupResults::default());
        let ready = |key| find_action(&detail, key).unwrap().availability == super::super::Availability::Ready;
        assert!(!ready("centre_nozzle") && !ready("probe_point") && !ready("lift_z"));
        assert!(ready("nozzle_here"), "reading the position moves nothing");
    }
}
