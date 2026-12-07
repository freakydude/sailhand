//! The extruder helper: heat, extrude a measured length, and work out the rotation distance from what is left to a
//! mark (`docs/Rotation_Distance.md` l.55-80). Klipper reports the value in use only as a console answer, so the
//! extrusion asks it first and the answer becomes the step's result.

use super::actions::{ActionId, InputId, InputKey, StepDetail, StepInput, StepInputs, StepNote, action};
use super::catalog::{Availability, HelperId, StepId};
use super::results::{ResultKey, SetupResults, StepResult};
use crate::commands::SetupEffect;
use crate::sources::PrinterStatus;
use crate::sources::klipper::commands::{self as klipper, ROTATION_DISTANCE};
use crate::sources::klipper::{DEFAULT_MIN_EXTRUDE_TEMP, ExtruderConfig, Setup};

/// The names of the values the steps keep and show.
pub const ROTATION_DISTANCE_VALUE: &str = "rotation_distance";
pub const LENGTH_VALUE: &str = "length";
pub const MARK_VALUE: &str = "mark";
pub const EXTRUDED_VALUE: &str = "extruded";

/// The longest measurement: 80 % of `max_extrude_only_distance`, as the mark lies 20 % further (Frank, 2026-12-07).
const LENGTH_SHARE_OF_LIMIT: f64 = 0.8;
/// The mark lies this much further than the length, so that it stays visible after extruding.
const MARK_FACTOR: f64 = 1.2;
/// The length offered first (Ellis' 100 mm), if the limit allows it.
const DEFAULT_LENGTH_MM: f64 = 100.0;
/// Shorter runs measure too coarsely to correct anything (assumed).
const MIN_LENGTH_MM: f64 = 10.0;
/// Slowly, so that the extruder does not slip: Klipper's guide uses F60 (`docs/Rotation_Distance.md` l.63-70).
const EXTRUDE_SPEED_MM_S: f64 = 1.0;
/// Off by more than this, measure again after setting (`docs/Rotation_Distance.md` l.76-80).
const MEASURE_AGAIN_ABOVE_MM: f64 = 2.0;
/// Klipper's guide rounds the new value to three decimals (`docs/Rotation_Distance.md` l.72-75).
const ROTATION_DECIMALS: usize = 3;
/// The prefix of the answer `Extruder '<name>' rotation distance set to %0.6f` (`extruder.py` l.130-131).
const ANSWER_PREFIX: &str = "Extruder '";
const ANSWER_MIDDLE: &str = "' rotation distance set to ";

pub(super) fn extruder_detail(
    setup: &Setup,
    status: &PrinterStatus,
    step: StepId,
    target: &str,
    inputs: &StepInputs,
    results: &SetupResults,
    detail: &mut StepDetail,
) {
    let Some(extruder) = setup.extruders.iter().find(|extruder| extruder.name == target) else { return };
    let entered = |step, input| {
        inputs.0.get(&InputKey { helper: HelperId::Extruder, step, target: Some(target.to_owned()), input }).copied()
    };
    match step {
        StepId::Heat => heat_detail(status, target, entered(StepId::Heat, InputId::ExtrudeTemperature), detail),
        StepId::Extrude => {
            extrude_detail(status, extruder, entered(StepId::Extrude, InputId::ExtrudeLength), detail);
        }
        StepId::RotationDistance => {
            let rest = entered(StepId::RotationDistance, InputId::RestToMark);
            rotation_detail(status, extruder, rest, results, detail);
        }
        _ => {}
    }
}

fn heat_detail(status: &PrinterStatus, heater: &str, entered: Option<f64>, detail: &mut StepDetail) {
    let limits = status.heaters.iter().find(|candidate| candidate.object == heater);
    let input = StepInput {
        id: InputId::ExtrudeTemperature,
        value: entered,
        min: Some(limits.and_then(|heater| heater.min_extrude_temp).unwrap_or(DEFAULT_MIN_EXTRUDE_TEMP)),
        max: limits.and_then(|heater| heater.max_temp),
    };
    let script = klipper::heater_target(heater, input.value.unwrap_or_default());
    let mut heat = action(ActionId::Heat, script, SetupEffect::Heats, false, status);
    if !input.is_valid() && heat.availability == Availability::Ready {
        heat.availability = Availability::NeedsInput;
    }
    detail.actions.push(heat);
    detail.actions.push(action(
        ActionId::HeatOff,
        klipper::heater_target(heater, 0.0),
        SetupEffect::Heats,
        false,
        status,
    ));
    detail.inputs.push(input);
}

fn extrude_detail(status: &PrinterStatus, extruder: &ExtruderConfig, entered: Option<f64>, detail: &mut StepDetail) {
    let max = (extruder.max_extrude_only_mm * LENGTH_SHARE_OF_LIMIT).floor();
    let input = StepInput {
        id: InputId::ExtrudeLength,
        value: Some(entered.unwrap_or(DEFAULT_LENGTH_MM.min(max))),
        min: Some(MIN_LENGTH_MM),
        max: Some(max),
    };
    let length = input.value.unwrap_or_default();
    detail.computed.push((MARK_VALUE.to_owned(), number(length * MARK_FACTOR, 0)));
    detail.inputs.push(input.clone());
    if status.extruder.active_name() != extruder.name {
        detail.notes.push(StepNote::ExtruderNotActive);
        return;
    }
    detail.notes.push(StepNote::MarkFilament);
    if status.motion.extrude_factor != 1.0 {
        detail.notes.push(StepNote::FlowFactorNotNormal);
    }
    let script =
        format!("{ROTATION_DISTANCE} EXTRUDER={}\n{}", extruder.name, klipper::extrude(length, EXTRUDE_SPEED_MM_S));
    let mut extrude = action(ActionId::Extrude, script, SetupEffect::Extrudes, false, status);
    if !input.is_valid() && extrude.availability == Availability::Ready {
        extrude.availability = Availability::NeedsInput;
    }
    detail.actions.push(extrude);
}

/// After an extrusion: the entered rest gives the new value. After setting it: the set value, and setting it again,
/// as a restart takes the configured one.
fn rotation_detail(
    status: &PrinterStatus,
    extruder: &ExtruderConfig,
    rest: Option<f64>,
    results: &SetupResults,
    detail: &mut StepDetail,
) {
    let key = |step| ResultKey { helper: HelperId::Extruder, step, target: Some(extruder.name.clone()) };
    let measured = results.get(&key(StepId::Extrude)).and_then(Measurement::of);
    let set = results.get(&key(StepId::RotationDistance));
    let set_value = set.and_then(|result| value_of(result, ROTATION_DISTANCE_VALUE));
    let set_after_measuring = set.is_some_and(|set| measured.as_ref().is_none_or(|measured| set.at >= measured.at));
    detail.notes.push(StepNote::RotationNotSaved);
    match measured.filter(|_| !set_after_measuring) {
        Some(measured) => measured_detail(status, extruder, &measured, rest, detail),
        None => {
            if set.is_none() {
                detail.notes.insert(0, StepNote::ExtrudeFirst);
            }
            if let Some(value) = set_value {
                detail.computed.push((ROTATION_DISTANCE_VALUE.to_owned(), number(value, ROTATION_DECIMALS)));
                if (value - extruder.rotation_distance).abs() > f64::EPSILON {
                    let script = set_script(&extruder.name, value);
                    detail.actions.push(action(
                        ActionId::SetRotationAgain,
                        script,
                        SetupEffect::Extrudes,
                        false,
                        status,
                    ));
                }
            }
        }
    }
}

fn measured_detail(
    status: &PrinterStatus,
    extruder: &ExtruderConfig,
    measured: &Measurement,
    rest: Option<f64>,
    detail: &mut StepDetail,
) {
    let mark = measured.length * MARK_FACTOR;
    let input = StepInput { id: InputId::RestToMark, value: rest, min: Some(0.0), max: Some(mark) };
    let new_value = input.is_valid().then(|| measured.corrected(input.value.unwrap_or_default())).flatten();
    if let Some((extruded, value)) = new_value {
        detail.computed.push((EXTRUDED_VALUE.to_owned(), number(extruded, 1)));
        detail.computed.push((ROTATION_DISTANCE_VALUE.to_owned(), number(value, ROTATION_DECIMALS)));
        if (extruded - measured.length).abs() > MEASURE_AGAIN_ABOVE_MM {
            detail.notes.push(StepNote::RotationMeasureAgain);
        }
    }
    let script = set_script(&extruder.name, new_value.map(|(_, value)| value).unwrap_or_default());
    let mut set = action(ActionId::SetRotation, script, SetupEffect::Extrudes, true, status);
    if new_value.is_none() && set.availability == Availability::Ready {
        set.availability = Availability::NeedsInput;
    }
    detail.actions.push(set);
    detail.inputs.push(input);
}

fn set_script(extruder: &str, value: f64) -> String {
    format!("{ROTATION_DISTANCE} EXTRUDER={extruder} DISTANCE={}", number(value, ROTATION_DECIMALS))
}

/// An extrusion: the rotation distance in use and the length asked for.
#[derive(Debug, PartialEq)]
struct Measurement {
    at: i64,
    used: f64,
    length: f64,
}

impl Measurement {
    fn of(result: &StepResult) -> Option<Self> {
        Some(Self {
            at: result.at,
            used: value_of(result, ROTATION_DISTANCE_VALUE)?,
            length: value_of(result, LENGTH_VALUE)?,
        })
    }

    /// What really went through and the rotation distance that makes it the asked length: `new = old * actual / asked`
    /// (`docs/Rotation_Distance.md` l.72-75), rounded as Klipper's guide does. `None` if nothing went through.
    fn corrected(&self, rest: f64) -> Option<(f64, f64)> {
        let extruded = self.length * MARK_FACTOR - rest;
        (extruded > 0.0).then(|| (extruded, round(self.used * extruded / self.length, ROTATION_DECIMALS)))
    }
}

fn value_of(result: &StepResult, name: &str) -> Option<f64> {
    result.values.iter().find(|(key, _)| key == name)?.1.parse().ok()
}

fn round(value: f64, decimals: usize) -> f64 {
    let scale = 10_f64.powi(decimals as i32);
    (value * scale).round() / scale
}

fn number(value: f64, decimals: usize) -> String {
    format!("{value:.decimals$}")
}

/// The result of a finished `SET_EXTRUDER_ROTATION_DISTANCE` run: with an extrusion the value in use and the length
/// (step Extrude), with `DISTANCE=` the value set (step Rotation distance); a bare question is none.
pub(super) fn rotation_result(script: &str, lines: &[&str], now: i64) -> Option<(ResultKey, StepResult)> {
    let (extruder, value) = lines.iter().find_map(|line| answer(line))?;
    let extrusion = script
        .lines()
        .find_map(|line| line.trim().strip_prefix("G1 E")?.split_whitespace().next()?.parse::<f64>().ok());
    let (step, values) = match extrusion {
        Some(length) => (
            StepId::Extrude,
            vec![(ROTATION_DISTANCE_VALUE.to_owned(), value.to_owned()), (LENGTH_VALUE.to_owned(), number(length, 1))],
        ),
        None if script.to_ascii_uppercase().contains("DISTANCE=") => {
            (StepId::RotationDistance, vec![(ROTATION_DISTANCE_VALUE.to_owned(), value.to_owned())])
        }
        None => return None,
    };
    let key = ResultKey { helper: HelperId::Extruder, step, target: Some(extruder.to_owned()) };
    Some((key, StepResult { at: now, section: None, values }))
}

/// `Extruder '<name>' rotation distance set to <value>` → name and value.
fn answer(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix(ANSWER_PREFIX)?;
    let (name, value) = rest.split_once(ANSWER_MIDDLE)?;
    Some((name, value.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Command;
    use crate::sources::klipper::Heater;

    fn extruder(limit: f64) -> ExtruderConfig {
        ExtruderConfig { name: "extruder".into(), rotation_distance: 22.6789, max_extrude_only_mm: limit }
    }

    fn setup() -> Setup {
        Setup { extruders: vec![extruder(150.0)], ..Setup::default() }
    }

    fn detail_of(step: StepId, inputs: &StepInputs, results: &SetupResults) -> StepDetail {
        let mut detail = StepDetail::default();
        extruder_detail(&setup(), &PrinterStatus::default(), step, "extruder", inputs, results, &mut detail);
        detail
    }

    fn entered(step: StepId, input: InputId, value: f64) -> StepInputs {
        let key = InputKey { helper: HelperId::Extruder, step, target: Some("extruder".into()), input };
        StepInputs([(key, value)].into())
    }

    fn script(detail: &StepDetail, id: ActionId) -> String {
        let action = detail.actions.iter().find(|action| action.id == id).unwrap();
        let Command::SetupScript { script, .. } = &action.command else { panic!() };
        script.clone()
    }

    fn result_at(at: i64, step: StepId, values: &[(&str, &str)]) -> (ResultKey, StepResult) {
        let key = ResultKey { helper: HelperId::Extruder, step, target: Some("extruder".into()) };
        let values = values.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
        (key, StepResult { at, section: None, values })
    }

    #[test]
    fn heating_needs_a_temperature_the_nozzle_extrudes_at() {
        let mut status = PrinterStatus::default();
        let heater = Heater {
            object: "extruder".into(),
            min_extrude_temp: Some(180.0),
            max_temp: Some(300.0),
            ..Heater::default()
        };
        status.heaters = vec![heater];
        let mut detail = StepDetail::default();
        extruder_detail(
            &setup(),
            &status,
            StepId::Heat,
            "extruder",
            &StepInputs::default(),
            &SetupResults::default(),
            &mut detail,
        );
        assert_eq!((detail.inputs[0].min, detail.inputs[0].max), (Some(180.0), Some(300.0)));
        assert_eq!(detail.actions[0].availability, Availability::NeedsInput);
        assert_eq!(script(&detail, ActionId::HeatOff), "M104 T0 S0");
        let inputs = entered(StepId::Heat, InputId::ExtrudeTemperature, 230.0);
        let mut detail = StepDetail::default();
        extruder_detail(&setup(), &status, StepId::Heat, "extruder", &inputs, &SetupResults::default(), &mut detail);
        assert_eq!(detail.actions[0].availability, Availability::Ready);
        assert_eq!(script(&detail, ActionId::Heat), "M104 T0 S230");
    }

    #[test]
    fn the_length_stays_below_the_limit_and_the_mark_lies_a_fifth_further() {
        let detail = detail_of(StepId::Extrude, &StepInputs::default(), &SetupResults::default());
        assert_eq!(detail.inputs[0].value, Some(100.0));
        assert_eq!(detail.inputs[0].max, Some(120.0), "80 % of 150 mm");
        assert_eq!(detail.computed, [(MARK_VALUE.to_owned(), "120".to_owned())]);
        let script = script(&detail, ActionId::Extrude);
        assert!(script.starts_with("SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder\n"), "{script}");
        assert!(script.contains("G1 E100 F60"), "{script}");

        let mut short = StepDetail::default();
        let setup = Setup { extruders: vec![extruder(50.0)], ..Setup::default() };
        let status = PrinterStatus::default();
        extruder_detail(
            &setup,
            &status,
            StepId::Extrude,
            "extruder",
            &StepInputs::default(),
            &SetupResults::default(),
            &mut short,
        );
        assert_eq!(short.inputs[0].value, Some(40.0), "Klipper's default of 50 mm allows 40");
    }

    #[test]
    fn only_the_active_extruder_extrudes() {
        let setup = Setup {
            extruders: vec![ExtruderConfig { name: "extruder1".into(), ..extruder(50.0) }],
            ..Setup::default()
        };
        let mut detail = StepDetail::default();
        let status = PrinterStatus::default();
        extruder_detail(
            &setup,
            &status,
            StepId::Extrude,
            "extruder1",
            &StepInputs::default(),
            &SetupResults::default(),
            &mut detail,
        );
        assert!(detail.actions.is_empty());
        assert_eq!(detail.notes, [StepNote::ExtruderNotActive]);
    }

    #[test]
    fn the_rest_to_the_mark_gives_the_new_rotation_distance() {
        let results = SetupResults(
            [result_at(100, StepId::Extrude, &[("rotation_distance", "22.678900"), ("length", "100.0")])].into(),
        );
        let waiting = detail_of(StepId::RotationDistance, &StepInputs::default(), &results);
        assert_eq!(waiting.actions[0].availability, Availability::NeedsInput);
        // Mark at 120 mm, 23 mm left: 97 mm went through, 22.6789 * 97 / 100 = 21.9985.
        let inputs = entered(StepId::RotationDistance, InputId::RestToMark, 23.0);
        let detail = detail_of(StepId::RotationDistance, &inputs, &results);
        assert_eq!(detail.computed[0], (EXTRUDED_VALUE.to_owned(), "97.0".to_owned()));
        assert_eq!(detail.computed[1], (ROTATION_DISTANCE_VALUE.to_owned(), "21.999".to_owned()));
        assert_eq!(detail.notes, [StepNote::RotationNotSaved, StepNote::RotationMeasureAgain]);
        assert!(detail.actions[0].confirm);
        assert_eq!(
            script(&detail, ActionId::SetRotation),
            "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder DISTANCE=21.999"
        );
    }

    #[test]
    fn after_setting_it_can_be_set_again_until_the_next_extrusion() {
        let measured = result_at(100, StepId::Extrude, &[("rotation_distance", "22.678900"), ("length", "100.0")]);
        let set = result_at(200, StepId::RotationDistance, &[("rotation_distance", "21.998000")]);
        let results = SetupResults([measured.clone(), set].into());
        let detail = detail_of(StepId::RotationDistance, &StepInputs::default(), &results);
        assert_eq!(detail.actions.len(), 1);
        assert_eq!(
            script(&detail, ActionId::SetRotationAgain),
            "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder DISTANCE=21.998"
        );
        assert_eq!(detail.notes, [StepNote::RotationNotSaved]);

        let again = result_at(300, StepId::Extrude, &[("rotation_distance", "21.998000"), ("length", "100.0")]);
        let results =
            SetupResults([again, result_at(200, StepId::RotationDistance, &[("rotation_distance", "21.998")])].into());
        let detail = detail_of(StepId::RotationDistance, &StepInputs::default(), &results);
        assert_eq!(detail.actions[0].id, ActionId::SetRotation);

        let nothing = detail_of(StepId::RotationDistance, &StepInputs::default(), &SetupResults::default());
        assert_eq!(nothing.notes, [StepNote::ExtrudeFirst, StepNote::RotationNotSaved]);
        assert!(nothing.actions.is_empty());
    }

    #[test]
    fn the_console_answer_becomes_the_result_of_the_step_that_asked() {
        let lines = ["Extruder 'extruder' rotation distance set to 22.678900"];
        let extrusion = "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder\nSAVE_GCODE_STATE NAME=x\nM83\nG1 E100 F60\nRESTORE_GCODE_STATE NAME=x";
        let (key, result) = rotation_result(extrusion, &lines, 7).unwrap();
        assert_eq!((key.step, key.target.as_deref()), (StepId::Extrude, Some("extruder")));
        assert_eq!(result.values[1], (LENGTH_VALUE.to_owned(), "100.0".to_owned()));
        let (key, _) =
            rotation_result("SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder DISTANCE=21.998", &lines, 8).unwrap();
        assert_eq!(key.step, StepId::RotationDistance);
        assert!(rotation_result("SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder", &lines, 9).is_none());
    }
}
