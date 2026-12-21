//! The checks of the hardware check: `STEPPER_BUZZ`, `QUERY_ENDSTOPS`/`M119`, `QUERY_PROBE`, `PROBE` and
//! `PROBE_ACCURACY`. Source: Klipper at f7e0207 (read 2026-12-07), cited as "fm l.<n>" for `klippy/extras/force_move.py`,
//! "qe l.<n>" for `query_endstops.py`, "pr l.<n>" for `probe.py`, "pe l.<n>" for `probe_eddy_current.py`, "lp l.<n>" for `load_cell_probe.py`, "st l.<n>"
//! for `klippy/stepper.py`, "mp l.<n>" for `manual_probe.py`; "pa l.<n>" for `probe_accuracy.py`, as moved there by
//! Klipper `9ef7a5b0` (read 2026-12-21). Measured values are made up ("assumed").
//! `query_endstops` has a `get_status` (qe l.22-23) and is listed; `force_move` has none.

use crate::gcode::CommandError;
use serde_json::{Map, Value, json};

/// One buzz is ten times a 1 mm move at 4 mm/s (fm l.9-12, 98-105: 0.25 s), 0.05 s, the move back, 0.45 s; the
/// toolhead waits for all of it: 10 s.
pub const BUZZ_SECONDS: f64 = 10.0;
/// The endstops Klipper registers: one per rail, named after its config section (st l.332, 339, 423: the rail's `config.get_name()`).
const ENDSTOPS: [&str; 3] = ["stepper_x", "stepper_y", "stepper_z"];
/// Defaults of `ProbeParameterHelper` (pr l.283-287): `speed`, `lift_speed` (= `speed`),
/// `sample_retract_dist`.
const PROBE_SPEED: f64 = 5.0;
const SAMPLE_RETRACT_DISTANCE: f64 = 2.0;
/// `SAMPLES` default of `PROBE_ACCURACY` (pr l.127) and the seconds a sample takes (assumed).
pub const DEFAULT_SAMPLES: i64 = 10;
const SAMPLE_SECONDS: f64 = 2.0;
/// Contact heights the made-up probe reports in mm, cycled through the samples (assumed; range far below 0.025).
const CONTACT_Z: [f64; 10] = [0.0125, 0.0100, 0.0138, 0.0113, 0.0125, 0.0088, 0.0150, 0.0113, 0.0125, 0.0100];

/// Which probe the profile has and what its commands do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ProbeKind {
    /// `[probe]` (simulated like a BLTouch): `QUERY_PROBE` works (pr l.611-621 passes `query_endstop`).
    Switch { x_offset: f64, y_offset: f64 },
    /// `[probe_eddy_current]`: no `query_endstop` (pe l.1055-1056), so `QUERY_PROBE` fails (pr l.77-78); the probe needs
    /// its `calibrate` table (pe l.743 `verify_calibrated`, `Must calibrate probe_eddy_current first`).
    Eddy { x_offset: f64, y_offset: f64, calibrated: bool },
    /// `[load_cell_probe]`: a nozzle probe without offsets that cannot be queried either (`load_cell_probe.py` l.693);
    /// probing needs the cell calibrated (`Load Cell not calibrated`, lp l.363-364), checked after the homing.
    LoadCell { calibrated: bool },
}

impl ProbeKind {
    pub fn offsets(self) -> (f64, f64) {
        match self {
            Self::Switch { x_offset, y_offset } | Self::Eddy { x_offset, y_offset, .. } => (x_offset, y_offset),
            Self::LoadCell { .. } => (0.0, 0.0),
        }
    }
}

/// `STEPPER_BUZZ STEPPER=<section name>` (fm l.93-106): a mux command over every stepper (fm l.51-55), so another
/// name is the mux error (gc l.317-336). It answers nothing and leaves the motors as they were. Returns the seconds
/// it takes.
pub fn stepper_buzz(stepper: Option<&str>, line: &str, names: &[String]) -> Result<f64, CommandError> {
    let stepper = stepper.ok_or_else(|| CommandError::new(format!("Error on '{line}': missing STEPPER")))?;
    if !names.iter().any(|name| name == stepper) {
        return Err(crate::printer::mux_error(stepper, "STEPPER", names));
    }
    Ok(BUZZ_SECONDS)
}

/// `QUERY_ENDSTOPS` (qe l.34-42): one raw line (`respond_raw`, no `// `) `<name>:open|TRIGGERED` per rail. The Z rail
/// has the probe as its endstop on an Eddy probe, which cannot be queried and reads false (pr l.231-234); the others
/// are MCU endstops reading 0 or 1 (`mcu.py` `query_endstop`). The fake's endstops are all open.
pub fn query_endstops_line() -> String {
    ENDSTOPS.iter().map(|name| format!("{name}:open")).collect::<Vec<_>>().join(" ")
}

/// `query_endstops.last_query` after a query (qe l.22-23), `{}` before.
pub fn endstops_status(queried: bool, eddy: bool) -> Value {
    let last_query: Map<String, Value> = ENDSTOPS
        .iter()
        .filter(|_| queried)
        .map(|name| {
            let open = if eddy && *name == "stepper_z" { json!(false) } else { json!(0) };
            ((*name).to_owned(), open)
        })
        .collect();
    json!({ "last_query": last_query })
}

/// `QUERY_PROBE` (pr l.75-83): the console line and the state `last_query` reports afterwards (pr l.82 `last_state`,
/// l.72 `get_status`); the simulated switch is open.
pub fn query_probe(kind: ProbeKind) -> Result<(String, bool), CommandError> {
    match kind {
        ProbeKind::Eddy { .. } | ProbeKind::LoadCell { .. } => {
            Err(CommandError::new("Probe does not support QUERY_PROBE"))
        }
        ProbeKind::Switch { .. } => Ok(("// probe: open".to_owned(), false)),
    }
}

/// `probe.last_probe_position` before the first `PROBE`: `gcode.Coord((0., 0., 0.))` (pr l.52), which pads to four values
/// (`klippy/gcode.py` l.11-16).
pub const INITIAL_PROBE_POSITION: [f64; 4] = [0.0; 4];

/// What `PROBE` leaves behind: the console lines and `last_probe_position`, `Coord((bed_x, bed_y, bed_z))` (pr l.90-92;
/// the same numbers as the `Result:` line, pr l.87-88).
#[derive(Debug)]
pub struct ProbeOutcome {
    pub lines: Vec<String>,
    pub position: [f64; 4],
}

/// The result of one probing (mp l.18-22 `create_probe_result`; the contact height itself is made up): `bed_x = x + x_offset`,
/// `bed_y = y + y_offset` and the contact height.
struct Sample {
    bed_x: f64,
    bed_y: f64,
    bed_z: f64,
}

fn sample(kind: ProbeKind, position: [f64; 4], index: usize) -> Sample {
    let (x_offset, y_offset) = kind.offsets();
    Sample { bed_x: position[0] + x_offset, bed_y: position[1] + y_offset, bed_z: CONTACT_Z[index % CONTACT_Z.len()] }
}

/// `Must home before probe` (pr l.356-357); only Z counts. The Eddy probe needs its table first.
fn check_can_probe(kind: ProbeKind, homed: [bool; 3]) -> Result<(), CommandError> {
    if matches!(kind, ProbeKind::Eddy { calibrated: false, .. }) {
        return Err(CommandError::new("Must calibrate probe_eddy_current first"));
    }
    if !homed[2] {
        return Err(CommandError::new("Must home before probe"));
    }
    if matches!(kind, ProbeKind::LoadCell { calibrated: false }) {
        return Err(CommandError::new("Load Cell not calibrated"));
    }
    Ok(())
}

/// The line `_probe` writes after each probing unless the command is `G28` (pr l.372-375).
fn report_line(result: &Sample) -> String {
    format!("// probe: at {:.3},{:.3} bed will contact at z={:.6}", result.bed_x, result.bed_y, result.bed_z)
}

/// Where the toolhead stands after `PROBE`: `probing_move` sets it to the position where the probe triggered
/// (`homing.py` l.125-133, `toolhead.set_position(haltpos)`; the small overrun is ignored). The contact height of the
/// bed is that Z minus the probe's `z_offset` (`manual_probe.py` l.18-22 `test_z - z_offset`).
pub fn probe_end_z(z_offset: f64) -> f64 {
    CONTACT_Z[0] + z_offset
}

/// Where it stands after `PROBE_ACCURACY`: the last sample's trigger Z, lifted by `sample_retract_dist` (pr l.149-151
/// lifts after every sample, the last one too: l.149-151).
pub fn probe_accuracy_end_z(samples: i64, z_offset: f64) -> f64 {
    CONTACT_Z[(samples as usize - 1) % CONTACT_Z.len()] + z_offset + SAMPLE_RETRACT_DISTANCE
}

/// `PROBE` (pr l.85-91 and the report l.372-375): the single probing and its two lines (checked 2026-12-08: both are
/// printed, `_probe` first, then `cmd_PROBE`).
pub fn probe(kind: ProbeKind, homed: [bool; 3], position: [f64; 4]) -> Result<ProbeOutcome, CommandError> {
    check_can_probe(kind, homed)?;
    let result = sample(kind, position, 0);
    let lines = vec![
        report_line(&result),
        // pr l.87-88
        format!("// Result: at {:.3},{:.3} estimate contact at z={:.6}", result.bed_x, result.bed_y, result.bed_z),
    ];
    Ok(ProbeOutcome { lines, position: [result.bed_x, result.bed_y, result.bed_z, 0.0] })
}

/// What a finished `PROBE_ACCURACY` leaves: the seconds it takes and `probe_accuracy.samples`, a coordinate padded to
/// four values per sample (pa l.62-63, `gcode.py` Coord).
#[derive(Debug)]
pub struct AccuracyRun {
    pub seconds: f64,
    pub samples: Vec<[f64; 4]>,
}

/// `PROBE_ACCURACY [SAMPLES=]` (pa l.19-68): the header comes first, then the checks of the first probing, then the
/// statistics over all samples (`calc_probe_z_average` in `probe.py`; the deviation is the population one, pa l.56-60).
/// The header goes to `console` even when a check fails.
pub fn probe_accuracy(
    kind: ProbeKind,
    samples: i64,
    homed: [bool; 3],
    position: [f64; 4],
    console: &mut Vec<String>,
) -> Result<AccuracyRun, CommandError> {
    console.push(format!(
        "// PROBE_ACCURACY at X:{:.3} Y:{:.3} Z:{:.3} (samples={samples} retract={SAMPLE_RETRACT_DISTANCE:.3} \
         speed={PROBE_SPEED:.1} lift_speed={PROBE_SPEED:.1})",
        position[0], position[1], position[2]
    ));
    check_can_probe(kind, homed)?;
    // Each sample runs `ProbeSessionHelper._probe` once (the dummy command has `SAMPLES=1`, pr l.136-146),
    // which reports it as `PROBE` does (pr l.373-375).
    let results: Vec<Sample> = (0..samples as usize).map(|index| sample(kind, position, index)).collect();
    console.extend(results.iter().map(report_line));
    let heights: Vec<f64> = results.iter().map(|result| result.bed_z).collect();
    let maximum = heights.iter().copied().fold(f64::MIN, f64::max);
    let minimum = heights.iter().copied().fold(f64::MAX, f64::min);
    let count = heights.len() as f64;
    let average = heights.iter().sum::<f64>() / count;
    let mut sorted = heights.clone();
    sorted.sort_by(f64::total_cmp);
    let middle = sorted.len() / 2;
    let median = if sorted.len() % 2 == 1 { sorted[middle] } else { f64::midpoint(sorted[middle - 1], sorted[middle]) };
    let deviation = (heights.iter().map(|z| (z - average).powi(2)).sum::<f64>() / count).sqrt();
    console.push(format!(
        "// probe accuracy results: maximum {maximum:.6}, minimum {minimum:.6}, range {:.6}, average {average:.6}, \
         median {median:.6}, standard deviation {deviation:.6}",
        maximum - minimum
    ));
    let samples = results.iter().map(|result| [result.bed_x, result.bed_y, result.bed_z, 0.0]).collect();
    Ok(AccuracyRun { seconds: count * SAMPLE_SECONDS, samples })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SWITCH: ProbeKind = ProbeKind::Switch { x_offset: 23.0, y_offset: -22.5 };
    const EDDY: ProbeKind = ProbeKind::Eddy { x_offset: -21.0, y_offset: 0.0, calibrated: true };
    const HOMED: [bool; 3] = [true; 3];
    const POSITION: [f64; 4] = [150.0, 150.0, 10.0, 0.0];

    fn names() -> Vec<String> {
        ["stepper_x", "stepper_y", "extruder"].map(str::to_owned).to_vec()
    }

    #[test]
    fn a_buzz_takes_ten_seconds_and_an_unknown_stepper_is_a_mux_error() {
        assert_eq!(stepper_buzz(Some("stepper_x"), "STEPPER_BUZZ STEPPER=stepper_x", &names()).unwrap(), 10.0);
        let error = stepper_buzz(Some("stepper_q"), "x", &names()).unwrap_err();
        assert_eq!(
            error.message(),
            "The value 'stepper_q' is not valid for STEPPER. Options: 'stepper_x', 'stepper_y', 'extruder'"
        );
        let error = stepper_buzz(None, "STEPPER_BUZZ", &names()).unwrap_err();
        assert_eq!(error.message(), "Error on 'STEPPER_BUZZ': missing STEPPER");
    }

    #[test]
    fn the_endstop_line_names_the_rails_and_the_status_fills_after_a_query() {
        assert_eq!(query_endstops_line(), "stepper_x:open stepper_y:open stepper_z:open");
        assert_eq!(endstops_status(false, false)["last_query"], json!({}));
        assert_eq!(endstops_status(true, false)["last_query"]["stepper_x"], 0);
        assert_eq!(endstops_status(true, true)["last_query"]["stepper_z"], false);
    }

    #[test]
    fn query_probe_works_on_a_switch_probe_only() {
        assert_eq!(query_probe(SWITCH).unwrap(), ("// probe: open".to_owned(), false));
        assert_eq!(query_probe(EDDY).unwrap_err().message(), "Probe does not support QUERY_PROBE");
    }

    #[test]
    fn probe_needs_z_homed_and_reports_the_probe_position() {
        assert_eq!(probe(SWITCH, [true, true, false], POSITION).unwrap_err().message(), "Must home before probe");
        let outcome = probe(SWITCH, HOMED, POSITION).unwrap();
        let lines = outcome.lines;
        assert_eq!(outcome.position, [173.0, 127.5, 0.0125, 0.0], "the status holds the numbers of the text");
        assert_eq!(lines[0], "// probe: at 173.000,127.500 bed will contact at z=0.012500");
        assert_eq!(lines[1], "// Result: at 173.000,127.500 estimate contact at z=0.012500");
        let uncalibrated = ProbeKind::Eddy { x_offset: -21.0, y_offset: 0.0, calibrated: false };
        assert_eq!(
            probe(uncalibrated, HOMED, POSITION).unwrap_err().message(),
            "Must calibrate probe_eddy_current first"
        );
    }

    #[test]
    fn probe_accuracy_writes_the_header_then_fails_unhomed_or_reports_the_statistics() {
        let mut console = Vec::new();
        let error = probe_accuracy(EDDY, 10, [true, true, false], POSITION, &mut console).unwrap_err();
        assert_eq!(error.message(), "Must home before probe");
        assert_eq!(
            console,
            ["// PROBE_ACCURACY at X:150.000 Y:150.000 Z:10.000 (samples=10 retract=2.000 speed=5.0 lift_speed=5.0)"]
        );

        let mut console = Vec::new();
        let run = probe_accuracy(EDDY, 10, HOMED, POSITION, &mut console).unwrap();
        assert_eq!(run.seconds, 20.0);
        assert_eq!(run.samples.len(), 10);
        assert_eq!(run.samples[1], [129.0, 150.0, 0.01, 0.0]);
        assert_eq!(console.len(), 12, "header, one report per sample, results");
        assert_eq!(console[1], "// probe: at 129.000,150.000 bed will contact at z=0.012500");
        assert_eq!(console[2], "// probe: at 129.000,150.000 bed will contact at z=0.010000");
        assert_eq!(
            console[11],
            "// probe accuracy results: maximum 0.015000, minimum 0.008800, range 0.006200, average 0.011770, \
             median 0.011900, standard deviation 0.001780"
        );
    }
}
