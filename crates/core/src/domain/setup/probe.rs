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
pub const RANGE_VALUE: &str = "range";

/// Klipper does not lift after `PROBE` (`probe.py` l.399-403); before moving X/Y the nozzle goes up this far. The
/// guide moves at Z 15 (`docs/Probe_Calibrate.md` l.34); 10 mm above the probed height is assumed to clear the bed.
const LIFT_MM: f64 = 10.0;
/// A range above this means the probe is not accurate enough (`docs/Probe_Calibrate.md` l.126-128).
const ACCURACY_RANGE_LIMIT_MM: f64 = 0.025;
/// The offsets as written into the configuration (assumed: the position is reported to 0.000001 mm, a thousandth
/// is far below what the mark shows).
const OFFSET_DECIMALS: usize = 3;
/// The line of `GET_POSITION` with the toolhead's position, `toolhead: X:%.6f Y:%.6f Z:%.6f E:%.6f`
/// (`gcode_move.py` l.278-290).
const TOOLHEAD_LINE: &str = "toolhead: ";
/// `probe accuracy results: maximum %.6f, minimum %.6f, range %.6f, average %.6f, median %.6f, standard deviation
/// %.6f` (`probe.py` l.166-169).
const ACCURACY_LINE: &str = "probe accuracy results: ";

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
            if result(StepId::ProbeAccuracy).and_then(|result| result.number(RANGE_VALUE)).is_some_and(range_too_wide) {
                detail.notes.push(StepNote::ProbeRangeHigh);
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
    let probe = format!("{PROBE}\n{GET_POSITION}");
    detail.actions.push(action(ActionId::ProbePoint, probe, SetupEffect::Moves, false, status));
    // Within the axis range like a jog; none at the top.
    let limits = moves::move_limits(setup, &status.motion);
    if let Some(lift) = moves::jog(&status.motion, Axis::Z, LIFT_MM, &limits) {
        detail.actions.push(action(ActionId::LiftZ, klipper::move_axes(&lift), SetupEffect::Moves, false, status));
    }
    detail.actions.push(action(ActionId::NozzleHere, GET_POSITION.to_owned(), SetupEffect::Quiet, false, status));
}

fn range_too_wide(range: f64) -> bool {
    range > ACCURACY_RANGE_LIMIT_MM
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

/// The toolhead's X and Y as `GET_POSITION` reports them.
fn toolhead_xy<'a>(lines: &[&'a str]) -> Option<(&'a str, &'a str)> {
    let position = lines.iter().find_map(|line| line.strip_prefix(TOOLHEAD_LINE))?;
    let axis = |letter: &str| position.split_whitespace().find_map(|part| part.strip_prefix(letter));
    Some((axis("X:")?, axis("Y:")?))
}

fn offset_key() -> ResultKey {
    ResultKey { helper: HelperId::Probe, step: StepId::ProbeOffset, target: None }
}

/// `PROBE` then `GET_POSITION`: where the toolhead stood when the probe triggered. A new point drops the nozzle's
/// position read for the last one.
pub(super) fn probe_point_result(lines: &[&str], now: i64) -> Option<(ResultKey, StepResult)> {
    let (x, y) = toolhead_xy(lines)?;
    let values = vec![(PROBE_X_VALUE.to_owned(), x.to_owned()), (PROBE_Y_VALUE.to_owned(), y.to_owned())];
    Some((offset_key(), StepResult { at: now, section: None, values }))
}

/// `GET_POSITION` with the nozzle over the mark, kept beside the probe's point.
pub(super) fn nozzle_result(lines: &[&str], results: &SetupResults, now: i64) -> Option<(ResultKey, StepResult)> {
    let (x, y) = toolhead_xy(lines)?;
    let key = offset_key();
    let mut values: Vec<(String, String)> = results
        .get(&key)
        .map(|result| {
            let probed = |name: &str| [PROBE_X_VALUE, PROBE_Y_VALUE].contains(&name);
            result.values.iter().filter(|(name, _)| probed(name)).cloned().collect()
        })
        .unwrap_or_default();
    values.extend([(NOZZLE_X_VALUE.to_owned(), x.to_owned()), (NOZZLE_Y_VALUE.to_owned(), y.to_owned())]);
    Some((key, StepResult { at: now, section: None, values }))
}

/// The statistics of `PROBE_ACCURACY`, named as Klipper names them (`standard deviation` as `standard_deviation`).
pub(super) fn accuracy_result(lines: &[&str], now: i64) -> Option<(ResultKey, StepResult)> {
    let statistics = lines.iter().find_map(|line| line.strip_prefix(ACCURACY_LINE))?;
    let values: Vec<(String, String)> = statistics
        .split(", ")
        .filter_map(|part| {
            let (name, value) = part.trim().rsplit_once(' ')?;
            value.parse::<f64>().ok()?;
            Some((name.replace(' ', "_"), value.to_owned()))
        })
        .collect();
    let key = ResultKey { helper: HelperId::Probe, step: StepId::ProbeAccuracy, target: None };
    (!values.is_empty()).then_some((key, StepResult { at: now, section: None, values }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::setup::find_action;
    use crate::sources::klipper::{KlippyState, Motion, PrintState};

    const ACCURACY: &str = "probe accuracy results: maximum 2.519999, minimum 2.505000, range 0.014999, \
                            average 2.511333, median 2.511250, standard deviation 0.004225";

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

    fn get_position(x: &str, y: &str) -> Vec<String> {
        vec![
            "mcu: stepper_x:1200 stepper_y:-400 stepper_z:5000".into(),
            format!("toolhead: X:{x} Y:{y} Z:15.000000 E:0.000000"),
            format!("gcode: X:{x} Y:{y} Z:15.000000 E:0.000000"),
        ]
    }

    fn lines(owned: &[String]) -> Vec<&str> {
        owned.iter().map(String::as_str).collect()
    }

    #[test]
    fn the_offset_is_the_nozzle_over_the_mark_minus_where_the_probe_triggered() {
        let probe = get_position("46.500000", "27.000000");
        let (key, probed) = probe_point_result(&lines(&probe), 10).unwrap();
        let results = SetupResults([(key.clone(), probed)].into());
        let nozzle = get_position("57.000000", "30.000000");
        let (_, both) = nozzle_result(&lines(&nozzle), &results, 20).unwrap();
        assert_eq!(
            xy_offset(&both).unwrap(),
            [("x_offset".to_owned(), "10.500".to_owned()), ("y_offset".to_owned(), "3.000".to_owned())]
        );
        let results = SetupResults([(key, both)].into());
        let detail = detail(&setup(ProbeKind::BlTouch), &homed_at(5.0), StepId::ProbeOffset, &results);
        assert_eq!(detail.computed[0], ("x_offset".to_owned(), "10.500".to_owned()));
        assert_eq!(detail.notes, [StepNote::ProbeOffsetSteps, StepNote::ProbeOffsetByHand]);

        let (_, again) = probe_point_result(&lines(&probe), 30).unwrap();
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
        assert_eq!(script.lines().collect::<Vec<_>>(), ["PROBE", "GET_POSITION"]);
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

    #[test]
    fn the_accuracy_line_gives_its_statistics_and_a_wide_range_is_noted() {
        let (key, result) = accuracy_result(&[ACCURACY], 4).unwrap();
        assert_eq!(result.values.len(), 6);
        assert_eq!(result.values[2], ("range".to_owned(), "0.014999".to_owned()));
        assert_eq!(result.values[5], ("standard_deviation".to_owned(), "0.004225".to_owned()));
        let results = SetupResults([(key.clone(), result)].into());
        let narrow = detail(&setup(ProbeKind::Probe), &homed_at(5.0), StepId::ProbeAccuracy, &results);
        assert!(narrow.notes.is_empty());
        let wide = StepResult { at: 5, section: None, values: vec![("range".into(), "0.031250".into())] };
        let results = SetupResults([(key, wide)].into());
        let detail = detail(&setup(ProbeKind::LoadCell), &homed_at(5.0), StepId::ProbeAccuracy, &results);
        assert_eq!(detail.notes, [StepNote::LoadCellNozzle, StepNote::ProbeRangeHigh]);
        assert!(accuracy_result(&["PROBE_ACCURACY at X:100.000 Y:100.000 Z:10.000"], 4).is_none());
    }
}
