//! Results that only the console shows: the answer of a finished setup script becomes the result of its step.

use super::endstop_phase::phase_result;
use super::extruder::rotation_result;
use super::hardware::{endstops_result, probe_query_result};
use super::load_cell::{diagnosis_result, test_tap_result};
use super::probe::{accuracy_result, nozzle_result, probe_point_result};
use super::resonance::{noise_result, shaper_result};
use super::results::{ResultKey, SetupResults, StepResult};
use crate::domain::macro_runs::{MacroRun, RunOutcome};
use crate::sources::klipper::commands::{
    ENDSTOP_PHASE_CALIBRATE, GET_POSITION, LOAD_CELL_DIAGNOSTIC, LOAD_CELL_TEST_TAP, MEASURE_AXES_NOISE, PROBE,
    PROBE_ACCURACY, QUERY_ENDSTOPS, QUERY_PROBE, ROTATION_DISTANCE, SHAPER_CALIBRATE,
};

/// What a run that Klipper finished found, if its command reports a result; `results` holds the earlier ones a run
/// adds to (the other axis of the shaper, the probe's point beside the nozzle's). A failed run finds nothing, except
/// a test tap whose time ran out.
pub fn console_result(run: &MacroRun, results: &SetupResults, now: i64) -> Option<(ResultKey, StepResult)> {
    let lines = response_lines(run);
    let name = run.name.to_ascii_uppercase();
    if name == LOAD_CELL_TEST_TAP {
        return test_tap_result(run, &lines, now);
    }
    if run.outcome != RunOutcome::Done {
        return None;
    }
    match name.as_str() {
        ROTATION_DISTANCE => rotation_result(&run.script, &lines, now),
        MEASURE_AXES_NOISE => noise_result(&lines, now),
        SHAPER_CALIBRATE => shaper_result(&lines, results, now),
        QUERY_ENDSTOPS => endstops_result(&lines, now),
        QUERY_PROBE => probe_query_result(&lines, now),
        PROBE => probe_point_result(&lines, now),
        GET_POSITION => nozzle_result(&lines, results, now),
        PROBE_ACCURACY => accuracy_result(&lines, now),
        LOAD_CELL_DIAGNOSTIC => diagnosis_result(&run.script, &lines, now),
        ENDSTOP_PHASE_CALIBRATE => phase_result(&run.script, &lines, now),
        _ => None,
    }
}

/// Each line of the run's responses without Klipper's `// ` mark; one response may hold several lines
/// (`klippy/gcode.py` l.250-254).
fn response_lines(run: &MacroRun) -> Vec<&str> {
    run.lines
        .iter()
        .flat_map(|line| line.message.lines())
        .map(|line| line.trim_start_matches("//").trim())
        .filter(|line| !line.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::macro_runs::MacroRuns;
    use crate::sources::moonraker_server::gcode_store::{ConsoleKind, ConsoleLine};

    fn finished(script: &str, message: &str, error: Option<String>) -> MacroRun {
        let mut runs = MacroRuns::default();
        runs.start(1, script, 0.0);
        runs.add_line(&ConsoleLine { kind: ConsoleKind::Response, message: message.into(), time: 1.0 });
        runs.finish(1, error, 2.0);
        runs.last(script.split_whitespace().next().unwrap()).unwrap().clone()
    }

    #[test]
    fn a_multi_line_answer_is_read_line_by_line_and_a_failed_run_finds_nothing() {
        let message = "// Fitted shaper 'mzv' frequency = 53.8 Hz (vibrations = 1.6%, smoothing ~= 0.071)\n\
                       // To avoid too much smoothing with 'mzv', suggested max_accel <= 8400 mm/sec^2\n\
                       // Recommended shaper_type_x = mzv, shaper_freq_x = 53.8 Hz";
        let run = finished("SHAPER_CALIBRATE AXIS=X", message, None);
        let (key, result) = console_result(&run, &SetupResults::default(), 4).unwrap();
        assert_eq!(key.step, super::super::StepId::Shaper);
        assert!(result.values.iter().any(|(name, value)| name == "max_accel_x" && value == "8400"));
        let failed = finished("SHAPER_CALIBRATE AXIS=X", message, Some("Must home axis first".into()));
        assert!(console_result(&failed, &SetupResults::default(), 4).is_none());
    }

    #[test]
    fn the_raw_endstop_line_without_a_mark_is_the_hardware_checks_result() {
        let run = finished("QUERY_ENDSTOPS", "stepper_x:open stepper_z:TRIGGERED", None);
        let (key, result) = console_result(&run, &SetupResults::default(), 4).unwrap();
        assert_eq!(key.step, super::super::StepId::Endstops);
        assert!(result.values.iter().any(|(name, value)| name == "stepper_z" && value == "TRIGGERED"));
    }

    #[test]
    fn a_probe_point_and_the_nozzle_over_it_come_from_two_runs_into_one_result() {
        let probed = finished(
            "PROBE\nGET_POSITION",
            "// probe: at 120.000,120.000 bed will contact at z=1.234560\n\
             // Result: at 120.000,120.000 estimate contact at z=1.234560\n\
             // mcu: stepper_x:9600 stepper_y:9600 stepper_z:400\n\
             // toolhead: X:120.000000 Y:120.000000 Z:1.234560 E:0.000000",
            None,
        );
        let (key, result) = console_result(&probed, &SetupResults::default(), 4).unwrap();
        assert_eq!(key.step, super::super::StepId::ProbeOffset);
        let mut results = SetupResults::default();
        results.0.insert(key.clone(), result);
        let nozzle = finished("GET_POSITION", "// toolhead: X:145.500000 Y:98.250000 Z:0.100000 E:0.000000", None);
        let (nozzle_key, nozzle_result) = console_result(&nozzle, &results, 5).unwrap();
        assert_eq!(nozzle_key, key);
        let value = |name: &str| nozzle_result.values.iter().find(|(key, _)| key == name).map(|(_, v)| v.as_str());
        assert_eq!((value("probe_x"), value("nozzle_x")), (Some("120.000000"), Some("145.500000")));
    }
}
