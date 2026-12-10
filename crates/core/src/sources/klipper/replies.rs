//! Values Klipper reports only as text in its answer to a command, read from the response lines (without the `// `
//! mark). Only where the core computes with the value; everything else a step shows as Klipper's answer.
//!
//! Each reader follows one line of Klipper's source, named beside it. Text changes more often than the status does:
//! a reader that does not find its line finds nothing, and the step shows Klipper's answer instead.

/// `Extruder '<name>' rotation distance set to <value>`, the answer with and without `DISTANCE=`
/// (`klippy/kinematics/extruder.py` l.130-131): the extruder and the value.
pub fn rotation_distance<'a>(lines: &[&'a str]) -> Option<(&'a str, &'a str)> {
    lines.iter().find_map(|line| {
        let (name, value) = line.strip_prefix("Extruder '")?.split_once("' rotation distance set to ")?;
        Some((name, value.trim()))
    })
}

/// The `max_accel` Klipper suggests for the shaper it recommends, per axis: `To avoid too much smoothing with
/// '<shaper>', suggested max_accel <= <value> mm/sec^2` for every fitted shaper (`klippy/extras/shaper_calibrate.py`
/// l.402-408), then `Recommended shaper_type_<axis> = <shaper>, …` (`klippy/extras/resonance_tester.py` l.489-492).
/// Returns axis, shaper and value.
pub fn suggested_max_accel<'a>(lines: &[&'a str]) -> Vec<(&'a str, &'a str, &'a str)> {
    let mut suggested: Vec<(&str, &str)> = Vec::new();
    let mut found = Vec::new();
    for line in lines {
        if let Some(suggestion) = suggestion(line) {
            suggested.push(suggestion);
        } else if let Some((axis, shaper)) = recommendation(line) {
            if let Some((_, accel)) = suggested.iter().find(|(fitted, _)| *fitted == shaper) {
                found.push((axis, shaper, *accel));
            }
            suggested.clear();
        }
    }
    found
}

/// The phase of one stepper in the report of `ENDSTOP_PHASE_CALIBRATE` without `STEPPER=`.
#[derive(Debug, Clone, PartialEq)]
pub struct StepperPhase<'a> {
    pub stepper: &'a str,
    /// `<phase>/<phases>`, as `trigger_phase` takes it.
    pub phase: &'a str,
    pub low: &'a str,
    pub high: &'a str,
}

/// `<stepper>: trigger_phase=<phase>/<phases> (range <low> to <high>)` for each primary stepper
/// (`klippy/extras/endstop_phase.py` l.207-208, l.211-219), or `No steppers found. (Be sure to home at least once.)`
/// (l.212-213), which is an empty report. `None` if the answer holds neither.
pub fn phase_report<'a>(lines: &[&'a str]) -> Option<Vec<StepperPhase<'a>>> {
    let phases: Vec<StepperPhase> = lines.iter().filter_map(|line| stepper_phase(line)).collect();
    let none = lines.iter().any(|line| line.starts_with("No steppers found."));
    (none || !phases.is_empty()).then_some(phases)
}

fn stepper_phase(line: &str) -> Option<StepperPhase<'_>> {
    let (stepper, rest) = line.split_once(": trigger_phase=")?;
    let (phase, range) = rest.split_once(" (range ")?;
    let (low, high) = range.strip_suffix(')')?.split_once(" to ")?;
    Some(StepperPhase { stepper, phase, low, high })
}

fn suggestion(line: &str) -> Option<(&str, &str)> {
    let (shaper, rest) =
        line.strip_prefix("To avoid too much smoothing with '")?.split_once("', suggested max_accel <= ")?;
    Some((shaper, rest.split_whitespace().next()?))
}

fn recommendation(line: &str) -> Option<(&str, &str)> {
    let (axis, rest) = line.strip_prefix("Recommended shaper_type_")?.split_once(" = ")?;
    let (shaper, _) = rest.split_once(", ")?;
    Some((axis, shaper))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rotation_distance_answer_names_the_extruder() {
        let lines = ["Extruder 'extruder' rotation distance set to 22.678000"];
        assert_eq!(rotation_distance(&lines), Some(("extruder", "22.678000")));
        assert_eq!(rotation_distance(&["Unknown answer"]), None);
    }

    #[test]
    fn the_phase_report_gives_each_stepper_or_none() {
        let lines = ["stepper_z: trigger_phase=7/64 (range 6 to 8)", "stepper_x: trigger_phase=12/64 (range 11 to 13)"];
        let report = phase_report(&lines).unwrap();
        assert_eq!(report[0], StepperPhase { stepper: "stepper_z", phase: "7/64", low: "6", high: "8" });
        assert_eq!(report.len(), 2);
        assert_eq!(phase_report(&["No steppers found. (Be sure to home at least once.)"]), Some(Vec::new()));
        assert_eq!(phase_report(&["Unknown command"]), None);
    }

    #[test]
    fn the_suggestion_belongs_to_the_recommended_shaper_of_its_axis() {
        let lines = [
            "Fitted shaper 'zv' frequency = 59.0 Hz (vibrations = 6.7%, smoothing ~= 0.053)",
            "To avoid too much smoothing with 'zv', suggested max_accel <= 12000 mm/sec^2",
            "To avoid too much smoothing with 'mzv', suggested max_accel <= 8400 mm/sec^2",
            "Recommended shaper_type_x = mzv, shaper_freq_x = 53.8 Hz",
            "To avoid too much smoothing with 'mzv', suggested max_accel <= 7000 mm/sec^2",
            "To avoid too much smoothing with 'ei', suggested max_accel <= 5100 mm/sec^2",
            "Recommended shaper_type_y = ei, shaper_freq_y = 61.2 Hz",
        ];
        assert_eq!(suggested_max_accel(&lines), [("x", "mzv", "8400"), ("y", "ei", "5100")]);
    }
}
