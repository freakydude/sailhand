//! Results that only the console shows: the answer of a finished setup script becomes the result of its step.

use super::extruder::rotation_result;
use super::resonance::{noise_result, shaper_result};
use super::results::{ResultKey, SetupResults, StepResult};
use crate::domain::macro_runs::{MacroRun, RunOutcome};
use crate::sources::klipper::commands::{MEASURE_AXES_NOISE, ROTATION_DISTANCE, SHAPER_CALIBRATE};

/// What a run that Klipper finished found, if its command reports a result; `results` holds the earlier ones a run
/// adds to (the other axis of the shaper).
pub fn console_result(run: &MacroRun, results: &SetupResults, now: i64) -> Option<(ResultKey, StepResult)> {
    if run.outcome != RunOutcome::Done {
        return None;
    }
    let lines = response_lines(run);
    let name = run.name.to_ascii_uppercase();
    match name.as_str() {
        ROTATION_DISTANCE => rotation_result(&run.script, &lines, now),
        MEASURE_AXES_NOISE => noise_result(&lines, now),
        SHAPER_CALIBRATE => shaper_result(&lines, results, now),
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
}
