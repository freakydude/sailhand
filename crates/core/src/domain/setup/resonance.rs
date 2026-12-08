//! The resonance helper: check the accelerometer, measure each axis with `SHAPER_CALIBRATE`, and read the
//! recommendation from the console (`docs/Measuring_Resonances.md` l.406-445). Klipper keeps only the shaper for
//! `SAVE_CONFIG`; the suggested `max_accel` exists only in the console.

use super::actions::{ActionId, StepDetail, StepNote, action};
use super::catalog::{HelperId, INPUT_SHAPER_SECTION, StepId};
use super::results::{ResultKey, SetupResults, StepResult};
use crate::commands::SetupEffect;
use crate::sources::PrinterStatus;
use crate::sources::klipper::commands::{MEASURE_AXES_NOISE, SHAPER_CALIBRATE};
use crate::sources::klipper::{Setup, accelerometer_query};
use std::collections::BTreeMap;

/// The values the steps keep and show; per axis with `_x` or `_y` behind.
pub const SHAPER_TYPE_VALUE: &str = "shaper_type";
pub const SHAPER_FREQ_VALUE: &str = "shaper_freq";
pub const MAX_ACCEL_VALUE: &str = "max_accel";
pub const NOISE_VALUE: &str = "noise";

/// An axis noise from here on points at a loose or faulty sensor (`docs/Measuring_Resonances.md` l.433-437).
const NOISE_SUSPECT: f64 = 1000.0;
const AXES: [&str; 2] = ["x", "y"];
const NOISE_AXES: [&str; 3] = ["x", "y", "z"];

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
    let result = |step| results.get(&ResultKey { helper: HelperId::Resonances, step, target: None });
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
            if let Some(result) = result(StepId::Accelerometer) {
                detail.computed.extend(result.values.iter().cloned());
                if noise_is_high(result) {
                    detail.notes.push(StepNote::NoiseHigh);
                }
            }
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
            if let Some(result) = result(StepId::Shaper) {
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

fn noise_is_high(result: &StepResult) -> bool {
    result.values.iter().filter_map(|(_, value)| value.parse::<f64>().ok()).any(|noise| noise >= NOISE_SUSPECT)
}

/// `Axes noise for xy-axis accelerometer: %.6f (x), %.6f (y), %.6f (z)` for each chip (`resonance_tester.py`
/// l.525-527): the highest noise of each axis.
pub(super) fn noise_result(lines: &[&str], now: i64) -> Option<(ResultKey, StepResult)> {
    let mut highest: BTreeMap<&str, f64> = BTreeMap::new();
    for line in lines.iter().filter(|line| line.starts_with("Axes noise for ")) {
        let Some((_, values)) = line.split_once(": ") else { continue };
        for part in values.split(", ") {
            let Some((value, axis)) = part.trim().split_once(" (") else { continue };
            let (Ok(value), Some(axis)) = (value.parse::<f64>(), axis.strip_suffix(')')) else { continue };
            let Some(axis) = NOISE_AXES.iter().find(|candidate| **candidate == axis) else { continue };
            let entry = highest.entry(axis).or_insert(value);
            *entry = entry.max(value);
        }
    }
    if highest.is_empty() {
        return None;
    }
    let values = NOISE_AXES
        .iter()
        .filter_map(|axis| Some((format!("{NOISE_VALUE}_{axis}"), format!("{:.1}", highest.get(axis)?))))
        .collect();
    let key = ResultKey { helper: HelperId::Resonances, step: StepId::Accelerometer, target: None };
    Some((key, StepResult { at: now, section: None, values }))
}

/// The recommendation of each measured axis: `To avoid too much smoothing with '<shaper>', suggested max_accel <= %.0f
/// mm/sec^2` for every fitted shaper (`shaper_calibrate.py` l.402-408), then `Recommended shaper_type_x = mzv,
/// shaper_freq_x = %.1f Hz` (`resonance_tester.py` l.489-492). Kept beside the other axis of an earlier run.
pub(super) fn shaper_result(lines: &[&str], results: &SetupResults, now: i64) -> Option<(ResultKey, StepResult)> {
    let key = ResultKey { helper: HelperId::Resonances, step: StepId::Shaper, target: None };
    let mut values = results.get(&key).map(|result| result.values.clone()).unwrap_or_default();
    let mut suggested: BTreeMap<&str, &str> = BTreeMap::new();
    let mut found = false;
    for line in lines {
        if let Some((shaper, accel)) = suggestion(line) {
            suggested.insert(shaper, accel);
        } else if let Some((axis, shaper, freq)) = recommendation(line) {
            let mut set = |name: &str, value: Option<&str>| {
                let name = format!("{name}_{axis}");
                values.retain(|(key, _)| *key != name);
                if let Some(value) = value {
                    values.push((name, value.to_owned()));
                }
            };
            set(SHAPER_TYPE_VALUE, Some(shaper));
            set(SHAPER_FREQ_VALUE, Some(freq));
            set(MAX_ACCEL_VALUE, suggested.get(shaper).copied());
            suggested.clear();
            found = true;
        }
    }
    found.then(|| (key, StepResult { at: now, section: Some(INPUT_SHAPER_SECTION.to_owned()), values }))
}

fn suggestion(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix("To avoid too much smoothing with '")?;
    let (shaper, rest) = rest.split_once("', suggested max_accel <= ")?;
    Some((shaper, rest.split_whitespace().next()?))
}

fn recommendation(line: &str) -> Option<(&str, &str, &str)> {
    let rest = line.strip_prefix("Recommended shaper_type_")?;
    let (axis, rest) = rest.split_once(" = ")?;
    let (shaper, rest) = rest.split_once(", ")?;
    let freq = rest.split_once(" = ")?.1.split_whitespace().next()?;
    AXES.contains(&axis).then_some((axis, shaper, freq))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Command;
    use crate::sources::klipper::HomedAxes;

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

    #[test]
    fn each_axis_keeps_its_shaper_and_the_suggestion_of_that_shaper() {
        let (key, result) = shaper_result(&X_RUN, &SetupResults::default(), 5).unwrap();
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
        let (_, both) = shaper_result(&y_run, &results, 9).unwrap();
        assert_eq!(both.value("shaper_type_x"), Some("mzv"), "the X run stays");
        assert_eq!(both.value("max_accel_y"), Some("6100"));
        assert!(shaper_result(&["Testing axis x"], &SetupResults::default(), 1).is_none());
    }

    #[test]
    fn the_shaper_step_shows_the_lower_suggestion_and_asks_before_each_axis() {
        let (key, result) = shaper_result(&X_RUN, &SetupResults::default(), 5).unwrap();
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
    fn the_highest_noise_per_axis_counts_and_1000_is_suspect() {
        let lines = [
            "Axes noise for xy-axis accelerometer: 12.345678 (x), 15.000000 (y), 30.100000 (z)",
            "Axes noise for z-axis accelerometer: 20.000000 (x), 1200.000000 (y), 2.000000 (z)",
        ];
        let (key, result) = noise_result(&lines, 3).unwrap();
        assert_eq!(
            result.values,
            [
                ("noise_x".to_owned(), "20.0".to_owned()),
                ("noise_y".to_owned(), "1200.0".to_owned()),
                ("noise_z".to_owned(), "30.1".to_owned())
            ]
        );
        let results = SetupResults([(key, result)].into());
        let detail = detail(&PrinterStatus::default(), StepId::Accelerometer, &results);
        assert_eq!(detail.notes, [StepNote::NoiseHigh]);
        assert_eq!(detail.actions[0].id, ActionId::QueryAccelerometer);
        assert!(noise_result(&["Testing axis x"], 3).is_none());
    }
}
