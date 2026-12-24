//! The last run of a step's script: its result, and what the step shows of it.
//!
//! A result comes from Klipper's status right after the run where Klipper keeps it ([`command_status`]), and from
//! its answer only where Klipper reports it as text and the core computes with it ([`replies`]). Every other answer,
//! and an answer a reader did not understand, the step shows as Klipper wrote it.

use super::INPUT_SHAPER_SECTION;
use super::changer::{gate_result, lane_result};
use super::endstop_phase::phase_result;
use super::extruder::rotation_result;
use super::hardware::{endstops_result, probe_query_result};
use super::probe::{accuracy_result, nozzle_result, probe_point_result};
use super::resonance::shaper_result;
use super::results::{ResultKey, SetupResults, StepResult};
use crate::domain::macro_runs::{MacroRun, RunOutcome};
use crate::sources::afc;
use crate::sources::happy_hare::commands as mmu;
use crate::sources::klipper::command_status;
use crate::sources::klipper::commands::{
    ENDSTOP_PHASE_CALIBRATE, GET_POSITION, PROBE, PROBE_ACCURACY, QUERY_ENDSTOPS, QUERY_PROBE, ROTATION_DISTANCE,
    SHAPER_CALIBRATE,
};

/// Klipper marks an error with `!! ` (`klippy/gcode.py` l.255-260); the run's outcome carries it already.
const ERROR_MARK: &str = "!!";

/// What a run that Klipper finished well found, if its command has a result; `results` holds the earlier ones a run
/// adds to (the other axis of the shaper, the probe's point beside the nozzle's).
pub fn run_result(run: &MacroRun, results: &SetupResults, now: i64) -> Option<(ResultKey, StepResult)> {
    if run.outcome != RunOutcome::Done {
        return None;
    }
    let status = run.status_after.as_ref();
    let lines = answer_lines(run);
    match run.name.to_ascii_uppercase().as_str() {
        QUERY_ENDSTOPS => Some(endstops_result(command_status::endstops(status?)?, now)),
        QUERY_PROBE => Some(probe_query_result(command_status::probe_triggered(status?)?, now)),
        PROBE => Some(probe_point_result(command_status::toolhead_xy(status?)?, now)),
        GET_POSITION => Some(nozzle_result(command_status::toolhead_xy(status?)?, results, now)),
        PROBE_ACCURACY => Some(accuracy_result(&command_status::probe_sample_heights(status?)?, now)),
        SHAPER_CALIBRATE => {
            let pending = command_status::pending_options(status?, INPUT_SHAPER_SECTION)?;
            shaper_result(&pending, &lines, results, now)
        }
        ROTATION_DISTANCE => rotation_result(&run.script, &lines, now),
        ENDSTOP_PHASE_CALIBRATE => phase_result(&run.script, &lines, now),
        command @ (mmu::TEST_MOVE
        | mmu::CALIBRATE_GEAR
        | mmu::CALIBRATE_ENCODER
        | mmu::CALIBRATE_GATE
        | mmu::CALIBRATE_BOWDEN) => gate_result(command, &run.script, status?, now),
        afc::CALIBRATE => lane_result(&run.script, &lines, now),
        _ => None,
    }
}

/// Where the step's last run stands.
#[derive(Debug, Clone, PartialEq)]
pub enum RunState {
    Running,
    /// Klipper refused or aborted it, or the connection ended; the reason as Klipper gave it.
    Failed(String),
    /// Finished; `read` tells whether the step took a result from it.
    Done {
        read: bool,
    },
}

/// What a step shows of its last run.
#[derive(Debug, Clone, PartialEq)]
pub struct StepRun {
    /// The first line of the script, as the console shows the command.
    pub command: String,
    /// Unix time in seconds when it was sent: where the console has it.
    pub started: f64,
    /// Unix time in seconds of Klipper's answer.
    pub ended: Option<f64>,
    pub state: RunState,
    /// Klipper's answer without the `// ` mark and the error, while the run goes on and once it has ended without a
    /// result; empty once the step took its result.
    pub answer: Vec<String>,
}

pub fn step_run(run: &MacroRun) -> StepRun {
    let state = match &run.outcome {
        RunOutcome::Running => RunState::Running,
        RunOutcome::Failed(reason) => RunState::Failed(reason.clone()),
        RunOutcome::Done => RunState::Done { read: run_result(run, &SetupResults::default(), 0).is_some() },
    };
    let answer = match state {
        RunState::Done { read: true } => Vec::new(),
        _ => answer_lines(run).into_iter().filter(|line| !line.starts_with(ERROR_MARK)).map(str::to_owned).collect(),
    };
    let command = run.script.lines().next().unwrap_or_default().trim().to_owned();
    StepRun { command, started: run.started, ended: run.ended, state, answer }
}

/// Each line of the run's responses without Klipper's `// ` mark; one response may hold several lines
/// (`klippy/gcode.py` l.250-254).
fn answer_lines(run: &MacroRun) -> Vec<&str> {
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
    use crate::domain::macro_runs::{MacroRuns, StatusAfter};
    use crate::sources::moonraker_server::gcode_store::{ConsoleKind, ConsoleLine};
    use serde_json::json;

    fn finished(script: &str, message: &str, error: Option<String>, status: Option<StatusAfter>) -> MacroRun {
        let mut runs = MacroRuns::default();
        runs.start(1, script, 0.0);
        runs.add_line(&ConsoleLine { kind: ConsoleKind::Response, message: message.into(), time: 1.0 });
        runs.finish(1, error, 2.0, status);
        runs.last(script.split_whitespace().next().unwrap()).unwrap().clone()
    }

    #[test]
    fn the_shaper_comes_from_the_status_and_its_suggestion_from_the_answer() {
        let message = "// Fitted shaper 'mzv' frequency = 53.8 Hz (vibrations = 1.6%, smoothing ~= 0.071)\n\
                       // To avoid too much smoothing with 'mzv', suggested max_accel <= 8400 mm/sec^2\n\
                       // Recommended shaper_type_x = mzv, shaper_freq_x = 53.8 Hz";
        let status = json!({ "configfile": { "save_config_pending_items": {
            "input_shaper": { "shaper_type_x": "mzv", "shaper_freq_x": "53.8" }
        } } });
        let run = finished("SHAPER_CALIBRATE AXIS=X", message, None, Some(status));
        let (key, result) = run_result(&run, &SetupResults::default(), 4).unwrap();
        assert_eq!(key.step, super::super::StepId::Shaper);
        assert_eq!(result.value("max_accel_x"), Some("8400"));
        assert_eq!(step_run(&run).state, RunState::Done { read: true });
        assert!(step_run(&run).answer.is_empty(), "the result stands for the answer");
    }

    #[test]
    fn a_failed_run_finds_nothing_and_shows_its_reason_once() {
        let message = "// Shaping X axis\n!! Must home axis first: 0.000 0.000 0.000 [0.000]";
        let run = finished("SHAPER_CALIBRATE AXIS=X", message, Some("Must home axis first: 0.000".into()), None);
        assert!(run_result(&run, &SetupResults::default(), 4).is_none());
        let shown = step_run(&run);
        assert_eq!(shown.state, RunState::Failed("Must home axis first: 0.000".into()));
        assert_eq!(shown.answer, ["Shaping X axis"]);
    }

    #[test]
    fn endstops_come_from_the_status_after_the_query() {
        let status = json!({ "query_endstops": { "last_query": { "x": 0, "z": 1 } } });
        let run = finished("QUERY_ENDSTOPS", "x:open z:TRIGGERED", None, Some(status));
        let (key, result) = run_result(&run, &SetupResults::default(), 4).unwrap();
        assert_eq!(key.step, super::super::StepId::Endstops);
        assert_eq!(result.value("z"), Some("TRIGGERED"));
        let without_status = finished("QUERY_ENDSTOPS", "x:open z:TRIGGERED", None, None);
        assert!(run_result(&without_status, &SetupResults::default(), 4).is_none());
        assert_eq!(step_run(&without_status).answer, ["x:open z:TRIGGERED"], "then Klipper's answer stands");
    }

    #[test]
    fn the_accuracy_comes_from_the_samples_in_the_status_and_else_stays_klippers_answer() {
        let message = "// probe accuracy results: maximum 0.015000, minimum 0.010000, range 0.005000";
        let samples = json!({ "probe_accuracy": { "samples": [[1.0, 2.0, 0.01, 0.0], [1.0, 2.0, 0.015, 0.0]] } });
        let run = finished("PROBE_ACCURACY SAMPLES=2", message, None, Some(samples));
        let (key, result) = run_result(&run, &SetupResults::default(), 4).unwrap();
        assert_eq!(key.step, super::super::StepId::ProbeAccuracy);
        assert_eq!((result.value("samples"), result.value("range")), (Some("2"), Some("0.005000")));
        assert!(step_run(&run).answer.is_empty());
        // Klipper before `9ef7a5b0`: no object, the answer stands.
        let older = finished("PROBE_ACCURACY SAMPLES=2", message, None, Some(json!({})));
        assert!(run_result(&older, &SetupResults::default(), 4).is_none());
        assert_eq!(step_run(&older).answer, [message.trim_start_matches("// ")]);
    }

    #[test]
    fn a_probe_point_and_the_nozzle_over_it_come_from_two_runs_into_one_result() {
        let at = |x: f64, y: f64| Some(json!({ "toolhead": { "position": [x, y, 1.2, 0.0] } }));
        let probed =
            finished("PROBE", "// Result: at 120.000,120.000 estimate contact at z=1.234560", None, at(120.0, 120.0));
        let (key, result) = run_result(&probed, &SetupResults::default(), 4).unwrap();
        assert_eq!(key.step, super::super::StepId::ProbeOffset);
        let results = SetupResults([(key.clone(), result)].into());
        let nozzle = finished("GET_POSITION", "// toolhead: X:145.500000 Y:98.250000", None, at(145.5, 98.25));
        let (nozzle_key, nozzle_result) = run_result(&nozzle, &results, 5).unwrap();
        assert_eq!(nozzle_key, key);
        assert_eq!(
            (nozzle_result.value("probe_x"), nozzle_result.value("nozzle_x")),
            (Some("120.000000"), Some("145.500000"))
        );
    }

    #[test]
    fn an_answer_without_a_result_is_shown_as_klipper_wrote_it() {
        let message = "// Axes noise for xy-axis accelerometer: 12.345678 (x), 15.000000 (y), 30.100000 (z)";
        let run = finished("MEASURE_AXES_NOISE", message, None, None);
        let shown = step_run(&run);
        assert_eq!(shown.state, RunState::Done { read: false });
        assert_eq!(shown.answer, ["Axes noise for xy-axis accelerometer: 12.345678 (x), 15.000000 (y), 30.100000 (z)"]);
        assert_eq!((shown.command.as_str(), shown.started), ("MEASURE_AXES_NOISE", 0.0));
    }
}
