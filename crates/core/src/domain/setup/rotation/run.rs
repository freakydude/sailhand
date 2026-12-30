//! What a finished script tells about a gear: how far it was turned, or the rotation distance it has now.

use super::detail::{ROTATION_DISTANCE_VALUE, result_key};
use crate::domain::macro_runs::{MacroRun, RunOutcome};
use crate::domain::setup::changer::parameter;
use crate::domain::setup::results::{ResultKey, StepResult};
use crate::domain::setup::run::answer_lines;
use crate::sources::happy_hare::{self, commands as mmu};
use crate::sources::klipper::commands::ROTATION_DISTANCE;
use crate::sources::klipper::replies;

const UNKNOWN_COMMAND: &str = "Unknown command:";

/// A gear that was turned for a measurement.
#[derive(Clone, Debug, PartialEq)]
pub struct MeasuredRun {
    /// The gear, as [`gears`](super::gears) names it.
    pub target: String,
    /// The rotation distance it was turned with; `None` for a gate that is not calibrated.
    pub used: Option<f64>,
    pub length: f64,
    /// Where the changer's encoder stands now.
    pub encoder_after: Option<f64>,
}

/// The measurement of a run that ended well; `None` for any other script.
pub fn measured_run(run: &MacroRun) -> Option<MeasuredRun> {
    if run.outcome != RunOutcome::Done {
        return None;
    }
    if run.name.eq_ignore_ascii_case(mmu::TEST_MOVE) {
        let status = run.status_after.as_ref()?;
        let gate = happy_hare::selected_gate(status)?;
        return Some(MeasuredRun {
            target: gate.to_string(),
            used: happy_hare::values_of_gate(status, gate).and_then(|values| values.gear),
            length: parameter(&run.script, "MOVE")?.parse().ok()?,
            encoder_after: happy_hare::encoder_position(status),
        });
    }
    if !run.name.eq_ignore_ascii_case(ROTATION_DISTANCE) {
        return None;
    }
    let length = run.script.lines().skip(1).find_map(turned_length)?;
    let answer = answer_lines(run);
    // Klipper only notes a command it does not know and ends well (`klippy/gcode.py` l.316).
    if answer.iter().any(|line| line.starts_with(UNKNOWN_COMMAND)) {
        return None;
    }
    let (target, used) = replies::rotation_distance(&answer)?;
    Some(MeasuredRun { target: target.to_owned(), used: Some(used.parse().ok()?), length, encoder_after: None })
}

/// The length a line turns a gear by: `G1 E100 F60`, `FORCE_MOVE … DISTANCE=100`, `LANE_MOVE … DISTANCE=100`.
fn turned_length(line: &str) -> Option<f64> {
    let extruded = line.trim().strip_prefix("G1 E").and_then(|rest| rest.split_whitespace().next());
    extruded.or_else(|| parameter(line, "DISTANCE"))?.parse().ok()
}

/// The result of `SET_EXTRUDER_ROTATION_DISTANCE … DISTANCE=`: the value set. A script that asks and turns has none.
pub(in crate::domain::setup) fn set_result(script: &str, lines: &[&str], now: i64) -> Option<(ResultKey, StepResult)> {
    parameter(script, "DISTANCE")?;
    let (extruder, value) = replies::rotation_distance(lines)?;
    let values = vec![(ROTATION_DISTANCE_VALUE.to_owned(), value.to_owned())];
    Some((result_key(extruder), StepResult { at: now, section: None, values }))
}
