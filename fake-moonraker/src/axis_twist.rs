//! `[axis_twist_compensation]` and `AXIS_TWIST_COMPENSATION_CALIBRATE`, X axis only. Source: Klipper
//! `klippy/extras/axis_twist_compensation.py` at f7e0207 (read 2026-12-07), cited as "atc l.<n>"; `manual_probe.py` as
//! "mp l.<n>". The measured values are made up. The module has no `get_status` (atc l.18-103), so Klipper does not
//! list it in `printer.objects.list` (`webhooks.py` l.483-486: only objects with `get_status`) and the fake does not
//! either.

use crate::gcode::CommandError;
use serde_json::{Map, Value, json};

pub const SECTION: &str = "axis_twist_compensation";
/// atc l.11.
pub const DEFAULT_SAMPLE_COUNT: i64 = 3;
/// Configured calibration line along X, assumed: it fits the 300 mm bed of the Voron profile and the Eddy probe's
/// `x_offset` of -21 mm (the probe reaches `x + 21`).
const CALIBRATE_START_X: f64 = 30.0;
const CALIBRATE_END_X: f64 = 270.0;
const CALIBRATE_Y: f64 = 150.0;
/// Prefix of every line of the wizard (atc l.267, 303, 359).
const PREFIX: &str = "AXIS_TWIST_COMPENSATION_CALIBRATE";

/// What `SAVE_CONFIG` writes into the section (atc l.332-336), as the file holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Compensation {
    offsets: Vec<f64>,
}

impl Compensation {
    /// `"{:.6f}"` joined by ", " (atc l.327-328).
    fn z_compensations(&self) -> String {
        self.offsets.iter().map(|offset| format!("{offset:.6}")).collect::<Vec<_>>().join(", ")
    }

    /// The options `configfile.set` receives (atc l.332-336); floats become `str(float)`, e.g. `30.0`.
    pub fn options(&self) -> Map<String, Value> {
        Map::from_iter([
            ("z_compensations".to_owned(), json!(self.z_compensations())),
            ("compensation_start_x".to_owned(), json!(format!("{CALIBRATE_START_X:?}"))),
            ("compensation_end_x".to_owned(), json!(format!("{CALIBRATE_END_X:?}"))),
        ])
    }

    /// The section as `configfile.settings` has it once the file holds the values (`getlists`/`getfloat`).
    fn settings(&self) -> Map<String, Value> {
        Map::from_iter([
            ("z_compensations".to_owned(), json!(self.offsets)),
            ("compensation_start_x".to_owned(), json!(CALIBRATE_START_X)),
            ("compensation_end_x".to_owned(), json!(CALIBRATE_END_X)),
        ])
    }
}

/// A running wizard: points done and the offsets measured so far.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    sample_count: usize,
    index: usize,
    offsets: Vec<f64>,
}

/// What the wizard does after a point was accepted.
#[derive(Debug)]
pub enum Step {
    /// The next point starts: console lines.
    Next(Vec<String>),
    /// The last point was accepted: console lines and the result `configfile.set` stores.
    Done(Vec<String>, Compensation),
}

impl Run {
    /// atc l.158-242 up to `_calibration`; the caller checks homing, which Klipper does at the first move.
    pub fn start(axis: &str, sample_count: i64) -> Result<Self, CommandError> {
        if sample_count < 2 {
            return Err(CommandError::new("SAMPLE_COUNT to probe must be at least 2")); // atc l.165-167
        }
        match axis {
            "X" => Ok(Self { sample_count: sample_count as usize, index: 0, offsets: Vec::new() }),
            // The fake configures no Y calibration (atc l.208-214; the text keeps the source's line breaks).
            "Y" => Err(CommandError::new(
                "AXIS_TWIST_COMPENSATION for Y axis requires\n                    \
                 calibrate_start_y, calibrate_end_y and calibrate_x\n                    \
                 to be defined\n                    ",
            )),
            _ => Err(CommandError::new("AXIS_TWIST_COMPENSATION_CALIBRATE: Invalid axis.")), // atc l.227-230
        }
    }

    /// The lines before the paper test of the current point (atc l.267-270; mp l.229-231, 256-286). The per-point
    /// probe line of `probe.py` l.374 is left out: the Eddy probe's own session was not read (assumed).
    pub fn point_lines(&self, start_height: f64) -> Vec<String> {
        vec![
            format!("{PREFIX}: Probing point {} of {}", self.index + 1, self.sample_count),
            "Starting manual Z probe. Use TESTZ to adjust position.\nFinish with ACCEPT or ABORT command.".to_owned(),
            format!("Z position: ?????? --> {start_height:.3} <-- ??????"),
        ]
    }

    /// `ACCEPT` at nozzle height `z`: the made-up probe triggered at `start_height` (atc l.307, assumed).
    pub fn accept(mut self, start_height: f64, z: f64) -> (Option<Self>, Step) {
        self.offsets.push(start_height - z);
        if self.offsets.len() < self.sample_count {
            self.index += 1;
            let lines = self.point_lines(start_height);
            return (Some(self), Step::Next(lines));
        }
        let average = self.offsets.iter().sum::<f64>() / self.offsets.len() as f64;
        // So that the offsets do not depend on the probe's z_offset (atc l.321-324).
        let offsets: Vec<f64> = self.offsets.iter().map(|offset| average - offset).collect();
        let lines = vec![
            "AXIS_TWIST_COMPENSATION state has been saved for the current session.  The SAVE_CONFIG command will \
             update the printer config file and restart the printer."
                .to_owned(), // atc l.354-357
            format!("{PREFIX}: Calibration complete, offsets: {offsets:?}, mean z_offset: {average:.6}"), // atc l.359-362
        ];
        (None, Step::Done(lines, Compensation { offsets }))
    }

    /// `ABORT`, or an `ACCEPT` that did not lower the nozzle (atc l.301-306).
    pub fn cancelled_line() -> String {
        format!("{PREFIX}: Probe cancelled, calibration aborted")
    }
}

/// What the section holds in `configfile.settings` and the file: the configured line and, once saved, the result.
pub fn settings(saved: Option<&Compensation>) -> Value {
    let mut section = Map::from_iter([
        ("horizontal_move_z".to_owned(), json!(5.0)), // atc l.13, 25
        ("speed".to_owned(), json!(50.0)),            // atc l.12, 27
        ("calibrate_start_x".to_owned(), json!(CALIBRATE_START_X)),
        ("calibrate_end_x".to_owned(), json!(CALIBRATE_END_X)),
        ("calibrate_y".to_owned(), json!(CALIBRATE_Y)),
    ]);
    if let Some(saved) = saved {
        section.extend(saved.settings());
    }
    Value::Object(section)
}

/// The raw file text of the section once the result is saved (lists as the file writes them).
pub fn raw(saved: Option<&Compensation>) -> Value {
    let mut section: Map<String, Value> = settings(None).as_object().map_or_default(|options| {
        options.iter().map(|(name, value)| (name.clone(), json!(value.to_string()))).collect()
    });
    if let Some(saved) = saved {
        section.extend(saved.options());
    }
    Value::Object(section)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::assert_matches;

    #[test]
    fn axes_and_sample_counts_are_checked_like_the_source() {
        assert!(Run::start("X", 3).is_ok());
        assert!(Run::start("X", 1).unwrap_err().to_string().contains("at least 2"));
        assert!(Run::start("Y", 3).unwrap_err().to_string().contains("calibrate_start_y, calibrate_end_y"));
        assert!(Run::start("x", 3).unwrap_err().to_string().contains("Invalid axis"));
    }

    #[test]
    fn the_offsets_are_taken_relative_to_their_mean() {
        let run = Run::start("X", 2).unwrap();
        let (run, step) = run.accept(2.0, 1.9);
        assert_matches!(step, Step::Next(_));
        let (finished, step) = run.unwrap().accept(2.0, 1.7);
        assert!(finished.is_none());
        let Step::Done(lines, compensation) = step else { panic!("the last point finishes") };
        assert!(lines[1].contains("mean z_offset: 0.200000"), "{lines:?}");
        assert_eq!(compensation.options()["z_compensations"], "0.100000, -0.100000");
    }
}
