//! The resonance helper: check the accelerometer, measure each axis with `SHAPER_CALIBRATE`, and keep the
//! recommendation (`docs/Measuring_Resonances.md` l.406-445). Klipper keeps only the shaper for `SAVE_CONFIG`; the
//! suggested `max_accel` exists only in its answer.

use super::actions::{ActionId, StepDetail, StepNote, action};
use super::catalog::{HelperId, StepId};
use super::pending::{INPUT_SHAPER_SECTION, is_unnoticed, pending_steps, waiting_values};
use super::results::{ResultKey, SetupResults, StepResult};
use crate::commands::SetupEffect;
use crate::sources::PrinterStatus;
use crate::sources::klipper::commands::{MEASURE_AXES_NOISE, SHAPER_CALIBRATE};
use crate::sources::klipper::replies;
use crate::sources::klipper::{Setup, accelerometer_query};

/// The values the steps keep and show; per axis with `_x` or `_y` behind.
pub const SHAPER_TYPE_VALUE: &str = "shaper_type";
pub const SHAPER_FREQ_VALUE: &str = "shaper_freq";
pub const MAX_ACCEL_VALUE: &str = "max_accel";

const AXES: [&str; 2] = ["x", "y"];

pub(super) fn resonance_detail(
    setup: &Setup,
    status: &PrinterStatus,
    step: StepId,
    results: &SetupResults,
    detail: &mut StepDetail,
) {
    if !setup.resonance_tester {
        return;
    }
    match step {
        StepId::Accelerometer => {
            // Neither moves anything, but both hold the toolhead: the query dwells 1 s (`adxl345.py` l.169-171), the
            // noise measurement 2 s (`resonance_tester.py` l.508-511), so a print refuses them.
            if !setup.accelerometers.is_empty() {
                let queries: Vec<String> = setup.accelerometers.iter().map(|chip| accelerometer_query(chip)).collect();
                let query = queries.join("\n");
                detail.actions.push(action(ActionId::QueryAccelerometer, query, SetupEffect::Heats, false, status));
            }
            let noise = MEASURE_AXES_NOISE.to_owned();
            detail.actions.push(action(ActionId::AxesNoise, noise, SetupEffect::Heats, false, status));
        }
        StepId::Shaper => {
            for (id, axis) in [(ActionId::ShaperX, "X"), (ActionId::ShaperY, "Y")] {
                let script = format!("{SHAPER_CALIBRATE} AXIS={axis}");
                detail.actions.push(action(id, script, SetupEffect::Moves, true, status));
            }
            detail.notes.push(StepNote::ShaperRisk);
            let homed = status.motion.homed;
            if !(homed.x && homed.y) {
                detail.notes.push(StepNote::HomeFirst);
            }
            let key = ResultKey { helper: HelperId::Resonances, step, target: None };
            let stored = results.get(&key);
            let waiting = waiting_values(&pending_steps(setup, status), results, &key);
            // Measured while Sailhand did not watch: what waits counts, not the older result.
            let unnoticed = is_unnoticed(&waiting, stored).then(|| shaper_result(&waiting, &[], results, 0)).flatten();
            if let Some(result) = unnoticed.as_ref().map(|(_, result)| result).or(stored) {
                shaper_values(result, detail);
            }
        }
        _ => {}
    }
}

/// The shaper of each measured axis and the lowest suggested `max_accel` of the two.
fn shaper_values(result: &StepResult, detail: &mut StepDetail) {
    let mut lowest: Option<f64> = None;
    for axis in AXES {
        for name in [SHAPER_TYPE_VALUE, SHAPER_FREQ_VALUE] {
            let name = format!("{name}_{axis}");
            if let Some(value) = result.value(&name) {
                detail.computed.push((name, value.to_owned()));
            }
        }
        let suggested = result.number(&format!("{MAX_ACCEL_VALUE}_{axis}"));
        lowest = match (lowest, suggested) {
            (Some(lowest), Some(suggested)) => Some(f64::min(lowest, suggested)),
            (lowest, suggested) => lowest.or(suggested),
        };
    }
    if let Some(lowest) = lowest {
        detail.computed.push((MAX_ACCEL_VALUE.to_owned(), format!("{lowest:.0}")));
        detail.notes.push(StepNote::MaxAccelByHand);
    }
}

/// After `SHAPER_CALIBRATE`: the shaper and frequency of each axis as they wait for `SAVE_CONFIG` (`pending`, set by
/// `shaper_calibrate.py` l.418-425), each with the `max_accel` Klipper suggested for that shaper in its answer. An
/// axis this run did not measure keeps its suggestion as long as its shaper stays the same.
pub(super) fn shaper_result(
    pending: &[(String, String)],
    lines: &[&str],
    results: &SetupResults,
    now: i64,
) -> Option<(ResultKey, StepResult)> {
    let key = ResultKey { helper: HelperId::Resonances, step: StepId::Shaper, target: None };
    let earlier = results.get(&key);
    let suggested = replies::suggested_max_accel(lines);
    let option = |name: &str| pending.iter().find(|(option, _)| option == name).map(|(_, value)| value.clone());
    let mut values = Vec::new();
    for axis in AXES {
        let type_name = format!("{SHAPER_TYPE_VALUE}_{axis}");
        let Some(shaper) = option(&type_name) else { continue };
        let freq_name = format!("{SHAPER_FREQ_VALUE}_{axis}");
        let accel_name = format!("{MAX_ACCEL_VALUE}_{axis}");
        let new_accel = suggested.iter().find(|(measured, fitted, _)| *measured == axis && *fitted == shaper);
        let kept_accel = earlier
            .filter(|earlier| earlier.value(&type_name) == Some(shaper.as_str()))
            .and_then(|earlier| earlier.value(&accel_name));
        let accel = new_accel.map(|(_, _, accel)| *accel).or(kept_accel).map(str::to_owned);
        values.push((type_name, shaper.clone()));
        values.extend(option(&freq_name).map(|freq| (freq_name, freq)));
        values.extend(accel.map(|accel| (accel_name, accel)));
    }
    (!values.is_empty()).then(|| (key, StepResult { at: now, section: Some(INPUT_SHAPER_SECTION.to_owned()), values }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Command;
    use crate::sources::klipper::{HomedAxes, PendingSection};

    const X_RUN: [&str; 6] = [
        "Testing axis x",
        "Fitted shaper 'zv' frequency = 56.7 Hz (vibrations = 9.3%, smoothing ~= 0.054)",
        "To avoid too much smoothing with 'zv', suggested max_accel <= 12000 mm/sec^2",
        "Fitted shaper 'mzv' frequency = 53.8 Hz (vibrations = 1.6%, smoothing ~= 0.071)",
        "To avoid too much smoothing with 'mzv', suggested max_accel <= 8400 mm/sec^2",
        "Recommended shaper_type_x = mzv, shaper_freq_x = 53.8 Hz",
    ];

    fn setup() -> Setup {
        Setup { resonance_tester: true, accelerometers: vec!["adxl345".into()], ..Setup::default() }
    }

    fn detail(status: &PrinterStatus, step: StepId, results: &SetupResults) -> StepDetail {
        let mut detail = StepDetail::default();
        resonance_detail(&setup(), status, step, results, &mut detail);
        detail
    }

    fn pending(options: &[(&str, &str)]) -> Vec<(String, String)> {
        options.iter().map(|(option, value)| ((*option).to_owned(), (*value).to_owned())).collect()
    }

    #[test]
    fn each_axis_keeps_its_shaper_and_the_suggestion_of_that_shaper() {
        let x_pending = pending(&[("shaper_type_x", "mzv"), ("shaper_freq_x", "53.8")]);
        let (key, result) = shaper_result(&x_pending, &X_RUN, &SetupResults::default(), 5).unwrap();
        assert_eq!(result.section.as_deref(), Some("input_shaper"));
        let value = |name: &str| result.value(name).map(str::to_owned);
        assert_eq!(value("shaper_type_x").as_deref(), Some("mzv"));
        assert_eq!(value("shaper_freq_x").as_deref(), Some("53.8"));
        assert_eq!(value("max_accel_x").as_deref(), Some("8400"));

        let y_run = [
            "To avoid too much smoothing with 'ei', suggested max_accel <= 6100 mm/sec^2",
            "Recommended shaper_type_y = ei, shaper_freq_y = 48.2 Hz",
        ];
        let results = SetupResults([(key, result)].into());
        let both_pending = pending(&[
            ("shaper_type_x", "mzv"),
            ("shaper_freq_x", "53.8"),
            ("shaper_type_y", "ei"),
            ("shaper_freq_y", "48.2"),
        ]);
        let (_, both) = shaper_result(&both_pending, &y_run, &results, 9).unwrap();
        assert_eq!(both.value("shaper_type_x"), Some("mzv"), "the X run stays");
        assert_eq!(both.value("max_accel_x"), Some("8400"), "with its suggestion");
        assert_eq!(both.value("max_accel_y"), Some("6100"));

        let (_, unread) = shaper_result(&x_pending, &["Answer in other words"], &SetupResults::default(), 1).unwrap();
        assert_eq!(unread.value("shaper_type_x"), Some("mzv"), "the shaper comes from the status");
        assert_eq!(unread.value("max_accel_x"), None);
        assert!(shaper_result(&[], &X_RUN, &SetupResults::default(), 1).is_none());
    }

    #[test]
    fn a_shaper_measured_elsewhere_shows_instead_of_the_older_result() {
        let old = pending(&[("shaper_type_x", "mzv"), ("shaper_freq_x", "53.8")]);
        let (key, result) = shaper_result(&old, &X_RUN, &SetupResults::default(), 5).unwrap();
        let results = SetupResults([(key, result)].into());
        let options = pending(&[("shaper_type_x", "ei"), ("shaper_freq_x", "60.1")]);
        let mut status = PrinterStatus::default();
        status.calibration.pending =
            vec![PendingSection { section: INPUT_SHAPER_SECTION.into(), options: Some(options.clone()) }];
        assert_eq!(detail(&status, StepId::Shaper, &results).computed, options, "without the old shaper's max_accel");
    }

    #[test]
    fn the_shaper_step_shows_the_lower_suggestion_and_asks_before_each_axis() {
        let x_pending = pending(&[("shaper_type_x", "mzv"), ("shaper_freq_x", "53.8")]);
        let (key, result) = shaper_result(&x_pending, &X_RUN, &SetupResults::default(), 5).unwrap();
        let mut values = result.values.clone();
        values.push(("max_accel_y".into(), "6100".into()));
        let results = SetupResults([(key, StepResult { values, ..result })].into());
        let mut status = PrinterStatus::default();
        status.motion.homed = HomedAxes::parse("xyz");
        let detail = detail(&status, StepId::Shaper, &results);
        assert!(detail.actions.iter().all(|action| action.confirm));
        let Command::SetupScript { script, effect } = &detail.actions[1].command else { panic!() };
        assert_eq!((script.as_str(), *effect), ("SHAPER_CALIBRATE AXIS=Y", SetupEffect::Moves));
        assert_eq!(detail.computed.last(), Some(&(MAX_ACCEL_VALUE.to_owned(), "6100".to_owned())));
        assert_eq!(detail.notes, [StepNote::ShaperRisk, StepNote::MaxAccelByHand]);
        let unhomed = self::detail(&PrinterStatus::default(), StepId::Shaper, &SetupResults::default());
        assert_eq!(unhomed.notes, [StepNote::ShaperRisk, StepNote::HomeFirst]);
    }

    #[test]
    fn the_accelerometer_step_queries_each_chip_and_measures_the_noise() {
        let detail = detail(&PrinterStatus::default(), StepId::Accelerometer, &SetupResults::default());
        let ids: Vec<ActionId> = detail.actions.iter().map(|action| action.id).collect();
        assert_eq!(ids, [ActionId::QueryAccelerometer, ActionId::AxesNoise]);
        assert!(detail.computed.is_empty(), "Klipper's answer is shown as it is");
    }
}
