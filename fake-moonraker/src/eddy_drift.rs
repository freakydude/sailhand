//! The coil temperature sensor of the Eddy probe (`[temperature_probe eddy]`) and its drift calibration, simplified.
//! Source: Klipper f7e0207, `klippy/extras/temperature_probe.py` (tp), `manual_probe.py` (mp), `gcode.py` (gc) and
//! `docs/Eddy_Probe.md`. The temperature is simulated (it rises while a calibration runs, as the bed and the nozzle
//! would heat the coil), the measured polynomials are made up, and the paper test of each sample is the fake's
//! `manual_probe`, which `calibration.rs` owns.

use crate::gcode::CommandError;
use serde_json::{Map, Value, json};

/// The object and section name: `temperature_probe <name of the Eddy probe>` (tp l.62, `config.get_name()`).
pub const SECTION: &str = "temperature_probe eddy";
/// What the coil reads on a cold printer (°C): made up.
const START_TEMPERATURE: f64 = 31.0;
/// `max_temp` of the section (°C): made up; the app takes the upper end of the target from it.
const MAX_TEMP: f64 = 100.0;
/// How fast the coil heats during a calibration and cools afterwards (°C per simulated second): made up.
const HEAT_RATE: f64 = 0.1;
const COOL_RATE: f64 = 0.02;
/// Defaults of the section (tp l.64-95, l.488-499): `min_temp` is `KELVIN_TO_CELSIUS`.
const MIN_TEMP: f64 = -273.15;
const SMOOTH_TIME: f64 = 2.0;
const HORIZONTAL_MOVE_Z: f64 = 2.0;
const RESTING_Z: f64 = 0.4;
const EXTRUDER_HEATING_Z: f64 = 50.0;
const MAX_VALIDATION_TEMP: f64 = 60.0;
/// Samples need at least this many (tp l.362 `expected_count < 3`, l.430 `sample_count >= 3`).
const MIN_SAMPLES: i64 = 3;
/// `STEP` default and minimum (tp l.359).
const DEFAULT_STEP: f64 = 2.0;
const MIN_STEP: f64 = 1.0;
/// The heights of one sample set (tp l.470 `DRIFT_SAMPLE_COUNT`); each gets a polynomial.
const POLYNOMIALS: usize = 9;
/// The made-up polynomial of height `i`: `a + b*x + c*x^2` with frequencies that fall with the height, so that no
/// curve overlaps the previous one (tp l.658-672 `_check_calibration`).
const POLYNOMIAL_A: f64 = 3_400_000.0;
const POLYNOMIAL_A_STEP: f64 = 50_000.0;
const POLYNOMIAL_B: f64 = -12.0;
const POLYNOMIAL_B_STEP: f64 = 0.5;
const POLYNOMIAL_C: f64 = -0.01;
const ALREADY_PROBING: &str = "Already in a manual Z probe. Use ABORT to abort it."; // mp l.166
const HINT_RESTART: &str = "The SAVE_CONFIG command will update the printer config file\nand restart the printer."; // tp l.652-655, l.545-549
const MIN_TEMP_OPTION: &str = "drift_calibration_min_temp";

/// One running calibration (`in_calibration`).
#[derive(Debug, Clone, PartialEq)]
struct Run {
    target: f64,
    step: f64,
    expected: i64,
    /// The coil temperature of each sample taken so far.
    samples: Vec<f64>,
    /// The temperature at which the next sample starts by itself (tp l.142-168); `None` while it waits for a command.
    next_auto_temp: Option<f64>,
}

/// What `SAVE_CONFIG` wrote, as the text of the file.
#[derive(Debug, Clone, Default, PartialEq)]
struct Saved {
    calibration_temp: Option<String>,
    drift_calibration: Option<String>,
    drift_calibration_min_temp: Option<String>,
}

/// The console lines and `SAVE_CONFIG` options a step of the calibration leaves.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    pub lines: Vec<String>,
    pub pending: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DriftProbe {
    temperature: f64,
    measured_min: f64,
    measured_max: f64,
    run: Option<Run>,
    total_expansion: f64,
    last_zero_pos: Option<f64>,
    saved: Saved,
    compensation_enabled: bool,
}

impl Default for DriftProbe {
    fn default() -> Self {
        Self {
            temperature: START_TEMPERATURE,
            measured_min: START_TEMPERATURE,
            measured_max: START_TEMPERATURE,
            run: None,
            total_expansion: 0.0,
            last_zero_pos: None,
            saved: Saved::default(),
            compensation_enabled: false,
        }
    }
}

impl DriftProbe {
    pub fn temperature(&self) -> f64 {
        self.temperature
    }

    pub fn in_calibration(&self) -> bool {
        self.run.is_some()
    }

    pub fn sample_count(&self) -> usize {
        self.run.as_ref().map_or(0, |run| run.samples.len())
    }

    /// The coil heats while a calibration runs (made up) and cools down to the start value otherwise. It never
    /// passes `max_temp` (assumption: Klipper would shut down there).
    pub fn advance(&mut self, seconds: f64) {
        self.temperature = if self.run.is_some() {
            (self.temperature + HEAT_RATE * seconds).min(MAX_TEMP)
        } else {
            (self.temperature - COOL_RATE * seconds).max(START_TEMPERATURE)
        };
        self.measured_min = self.measured_min.min(self.temperature);
        self.measured_max = self.measured_max.max(self.temperature);
    }

    /// `TEMPERATURE_PROBE_NEXT` takes the sample before the automatic one (tp l.406-408).
    pub fn note_next_sample(&mut self) {
        if let Some(run) = self.run.as_mut() {
            run.next_auto_temp = None;
        }
    }

    /// Whether the next sample starts by itself now (tp l.142-168); asking resets the trigger like Klipper does.
    pub fn take_due_sample(&mut self) -> bool {
        let temperature = self.temperature;
        let Some(run) = self.run.as_mut() else { return false };
        if run.next_auto_temp.is_some_and(|next| temperature >= next) {
            run.next_auto_temp = None;
            return true;
        }
        false
    }

    /// The `PROBE` key of the mux commands (gc l.317-335); a missing key is gc l.70-71.
    pub fn check_probe(line: &str, probe: Option<&str>) -> Result<(), CommandError> {
        let name = SECTION.split_once(' ').map_or(SECTION, |(_, name)| name);
        let Some(probe) = probe else { return Err(CommandError::new(format!("Error on '{line}': missing PROBE"))) };
        if probe == name {
            return Ok(());
        }
        let hint = if !probe.is_empty() && name.contains(probe) {
            format!(". Did you mean '{name}'?")
        } else {
            format!(". Options: '{name}'")
        };
        Err(CommandError::new(format!("The value '{probe}' is not valid for PROBE{hint}")))
    }

    /// `TEMPERATURE_PROBE_CALIBRATE` after the checks of the printer (tp l.334-366); the first sample's manual probe
    /// is the caller's.
    pub fn begin(&mut self, line: &str, target: Option<&str>, step: Option<&str>) -> Result<(), CommandError> {
        if self.run.is_some() {
            return Err(CommandError::new(
                "Already in probe drift calibration. Use TEMPERATURE_PROBE_COMPLETE or ABORT to exit.",
            ));
        }
        let current = self.temperature;
        let target = parse_float(line, "TARGET", target, None)?
            .ok_or_else(|| CommandError::new(format!("Error on '{line}': missing TARGET")))?;
        if target <= current {
            return Err(CommandError::new(format!("Error on '{line}': TARGET must be above {current:?}")));
        }
        let step = parse_float(line, "STEP", step, Some(MIN_STEP))?.unwrap_or(DEFAULT_STEP);
        let expected = ((target - current) / step + 0.5) as i64;
        if expected < MIN_SAMPLES {
            return Err(CommandError::new(format!(
                "Invalid STEP and/or TARGET parameters resulted in too few expected samples: {expected}"
            )));
        }
        self.compensation_enabled = false; // tp l.619-621 `start_calibration`
        self.run = Some(Run { target, step, expected, samples: Vec::new(), next_auto_temp: None });
        Ok(())
    }

    /// Whether the nozzle may start the next paper test: only while a calibration runs.
    /// `bed_z` is the height the paper test ended at (tp l.208-237 `_manual_probe_finalize`).
    pub fn take_sample(&mut self, bed_z: f64) -> Outcome {
        let Some(run) = self.run.as_mut() else { return Outcome::default() };
        if let Some(last) = self.last_zero_pos {
            self.total_expansion += last - bed_z;
        }
        self.last_zero_pos = Some(bed_z);
        let temperature = self.temperature;
        run.samples.push(temperature);
        if temperature >= run.target {
            return self.finish(true, None);
        }
        let next = temperature + run.step;
        run.next_auto_temp = Some(next);
        let line = format!(
            "{SECTION}: collected sample {}/{} at temp {temperature:.2}C, next sample scheduled at temp {next:.2}C",
            run.samples.len(),
            run.expected
        ); // tp l.202-206
        Outcome { lines: vec![line], pending: Map::new() }
    }

    /// `TEMPERATURE_PROBE_COMPLETE` (tp l.428-430): finishes with what it has if there are enough samples.
    pub fn complete(&mut self) -> Outcome {
        let enough = self.sample_count() as i64 >= MIN_SAMPLES;
        self.finish(enough, None)
    }

    /// `ABORT` and an aborted paper test (tp l.209-212, l.433-434).
    pub fn abort(&mut self) -> Outcome {
        self.finish(false, None)
    }

    /// `_finalize_drift_cal` (tp l.239-275) with `finish_calibration` (tp l.623-656).
    fn finish(&mut self, success: bool, message: Option<String>) -> Outcome {
        let run = self.run.take();
        self.total_expansion = 0.0;
        self.last_zero_pos = None;
        let mut outcome = Outcome::default();
        let samples = run.map(|run| run.samples).unwrap_or_default();
        let mut message = message;
        let mut success = success;
        if success {
            if (samples.len() as i64) < MIN_SAMPLES {
                success = false;
                message = Some("calibration error, not enough samples".to_owned()); // tp l.630-632
            } else {
                outcome.pending = drift_options(samples[0]);
                outcome.lines.push(format!("{SECTION}: generated {POLYNOMIALS} 2D polynomials\n{HINT_RESTART}"));
            }
        }
        if !success {
            outcome.lines.push(message.unwrap_or_else(|| format!("{SECTION}: calibration aborted"))); // tp l.263-275
        }
        outcome
    }

    /// `note_z_calibration_finish` (tp l.540-550): the temperature of the Z heights, the mean of start and end,
    /// which is the same here as no time passes.
    pub fn note_z_calibration(&self) -> Outcome {
        let value = format!("{:.6} ", self.temperature);
        let line = format!(
            "{SECTION}: Z Calibration Temperature set to {:.2}. The SAVE_CONFIG command will update the printer config \
             file and restart the printer.",
            self.temperature
        );
        let pending = Map::from_iter([("calibration_temp".to_owned(), json!(value))]);
        Outcome { lines: vec![line], pending }
    }

    /// `printer.objects.query` fields of the object (tp l.446-458).
    pub fn status(&self) -> Value {
        json!({
            "temperature": self.temperature,
            "measured_min_temp": round_2(self.measured_min),
            "measured_max_temp": round_2(self.measured_max),
            "in_calibration": self.run.is_some(),
            "estimated_expansion": self.total_expansion,
            "compensation_enabled": self.compensation_enabled,
        })
    }

    /// `SAVE_CONFIG` writes the pending options; compensation is on again when both a table and a Z temperature
    /// exist (tp l.510-512, after the restart).
    pub fn write(&mut self, options: &Map<String, Value>) {
        let text = |option: &str| options.get(option).and_then(Value::as_str).map(str::to_owned);
        self.saved.calibration_temp = text("calibration_temp").or(self.saved.calibration_temp.take());
        self.saved.drift_calibration = text("drift_calibration").or(self.saved.drift_calibration.take());
        self.saved.drift_calibration_min_temp = text(MIN_TEMP_OPTION).or(self.saved.drift_calibration_min_temp.take());
        self.compensation_enabled = self.saved.drift_calibration.is_some() && self.calibration_temp() > 1e-6;
    }

    fn calibration_temp(&self) -> f64 {
        number(self.saved.calibration_temp.as_deref())
    }

    /// `configfile.settings` of the section: what the file holds and the defaults.
    pub fn settings(&self) -> Value {
        json!({
            "sensor_type": SENSOR_TYPE,
            "min_temp": MIN_TEMP,
            "max_temp": MAX_TEMP,
            "smooth_time": SMOOTH_TIME,
            "horizontal_move_z": HORIZONTAL_MOVE_Z,
            "resting_z": RESTING_Z,
            "extruder_heating_z": EXTRUDER_HEATING_Z,
            "max_validation_temp": MAX_VALIDATION_TEMP,
            "calibration_temp": self.calibration_temp(),
            "drift_calibration_min_temp": number(self.saved.drift_calibration_min_temp.as_deref()),
            "drift_calibration": self.saved.drift_calibration,
        })
    }

    /// `configfile.config`: the options written in the file.
    pub fn raw(&self) -> Value {
        let mut options = Map::new();
        options.insert("sensor_type".to_owned(), json!(SENSOR_TYPE));
        options.insert("sensor_pin".to_owned(), json!(SENSOR_PIN));
        options.insert("max_temp".to_owned(), json!(MAX_TEMP.to_string()));
        for (option, value) in [
            ("calibration_temp", &self.saved.calibration_temp),
            ("drift_calibration", &self.saved.drift_calibration),
            (MIN_TEMP_OPTION, &self.saved.drift_calibration_min_temp),
        ] {
            if let Some(value) = value {
                options.insert(option.to_owned(), json!(value));
            }
        }
        Value::Object(options)
    }
}

/// Assumed: a thermistor on the coil, as on common Eddy boards (the docs leave the sensor open, Config_Reference
/// l.2850-2858); the pin is made up.
const SENSOR_TYPE: &str = "Generic 3950";
const SENSOR_PIN: &str = "eddy:PA3";

/// `gcmd.get_float` (gc l.65-96): a missing value is `None` (the caller decides), a bad one is an error.
fn parse_float(line: &str, name: &str, text: Option<&str>, minimum: Option<f64>) -> Result<Option<f64>, CommandError> {
    let Some(text) = text else { return Ok(None) };
    let value: f64 = text
        .trim()
        .parse()
        .ok()
        .filter(|value: &f64| value.is_finite())
        .ok_or_else(|| CommandError::new(format!("Error on '{line}': unable to parse {text}")))?;
    match minimum {
        Some(minimum) if value < minimum => {
            Err(CommandError::new(format!("Error on '{line}': {name} must have minimum of {minimum:?}")))
        }
        _ => Ok(Some(value)),
    }
}

/// `drift_calibration` and `drift_calibration_min_temp` as `configfile.set` stores them (tp l.646-650): a line of
/// `a, b, c` per height after a line break, and Python's `str` of the first sample's temperature.
fn drift_options(min_temp: f64) -> Map<String, Value> {
    let lines: Vec<String> = (0..POLYNOMIALS)
        .map(|index| {
            let step = index as f64;
            let a = POLYNOMIAL_A - POLYNOMIAL_A_STEP * step;
            let b = POLYNOMIAL_B + POLYNOMIAL_B_STEP * step;
            format!("{a:.6}, {b:.6}, {POLYNOMIAL_C:.6}")
        })
        .collect();
    Map::from_iter([
        ("drift_calibration".to_owned(), json!(format!("\n{}", lines.join("\n")))),
        (MIN_TEMP_OPTION.to_owned(), json!(format!("{min_temp:?}"))),
    ])
}

fn number(text: Option<&str>) -> f64 {
    text.and_then(|text| text.trim().parse().ok()).unwrap_or_default()
}

fn round_2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// What `verify_no_manual_probe` answers while a paper test runs (mp l.162-168).
pub fn already_probing() -> CommandError {
    CommandError::new(ALREADY_PROBING)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &str = "TEMPERATURE_PROBE_CALIBRATE PROBE=eddy TARGET=";

    fn begin(target: &str) -> Result<DriftProbe, CommandError> {
        let mut probe = DriftProbe::default();
        probe.begin(&format!("{LINE}{target}"), Some(target), None).map(|()| probe)
    }

    #[test]
    fn a_target_that_gives_fewer_than_three_samples_is_refused() {
        // (35 - 31) / 2 + .5 = 2
        let error = begin("35").unwrap_err();
        assert_eq!(error.message(), "Invalid STEP and/or TARGET parameters resulted in too few expected samples: 2");
        assert!(begin("37").is_ok());
    }

    #[test]
    fn the_target_must_lie_above_the_coil_temperature() {
        let error = begin("31").unwrap_err();
        assert_eq!(
            error.message(),
            "Error on 'TEMPERATURE_PROBE_CALIBRATE PROBE=eddy TARGET=31': TARGET must be above 31.0"
        );
        assert!(begin("abc").unwrap_err().message().ends_with("unable to parse abc"));
        let mut probe = DriftProbe::default();
        let error = probe.begin("TEMPERATURE_PROBE_CALIBRATE PROBE=eddy", None, None).unwrap_err();
        assert_eq!(error.message(), "Error on 'TEMPERATURE_PROBE_CALIBRATE PROBE=eddy': missing TARGET");
    }

    #[test]
    fn the_step_has_a_minimum_of_one() {
        let mut probe = DriftProbe::default();
        let error = probe.begin("L", Some("60"), Some("0.5")).unwrap_err();
        assert_eq!(error.message(), "Error on 'L': STEP must have minimum of 1.0");
    }

    #[test]
    fn a_second_calibration_is_refused_while_one_runs() {
        let mut probe = begin("40").unwrap();
        assert!(probe.begin("L", Some("40"), None).unwrap_err().message().starts_with("Already in probe drift"));
    }

    #[test]
    fn the_probe_key_names_the_probe() {
        assert!(DriftProbe::check_probe("L", Some("eddy")).is_ok());
        assert_eq!(
            DriftProbe::check_probe("L", Some("other")).unwrap_err().message(),
            "The value 'other' is not valid for PROBE. Options: 'eddy'"
        );
        assert_eq!(
            DriftProbe::check_probe("L", Some("ed")).unwrap_err().message(),
            "The value 'ed' is not valid for PROBE. Did you mean 'eddy'?"
        );
        assert_eq!(DriftProbe::check_probe("L", None).unwrap_err().message(), "Error on 'L': missing PROBE");
    }

    #[test]
    fn the_coil_heats_during_a_calibration_and_cools_afterwards_but_not_below_the_start() {
        let mut probe = begin("40").unwrap();
        probe.advance(20.0);
        assert!((probe.temperature() - 33.0).abs() < 1e-9);
        probe.abort();
        probe.advance(10_000.0);
        assert_eq!(probe.temperature(), START_TEMPERATURE);
        assert_eq!(probe.status()["measured_max_temp"], 33.0);
    }

    #[test]
    fn samples_schedule_the_next_one_and_the_last_finishes_with_the_options() {
        let mut probe = begin("37").unwrap();
        let first = probe.take_sample(0.5);
        assert_eq!(
            first.lines,
            ["temperature_probe eddy: collected sample 1/3 at temp 31.00C, next sample scheduled at temp 33.00C"]
        );
        assert!(!probe.take_due_sample());
        probe.advance(20.0);
        assert!(probe.take_due_sample());
        assert!(!probe.take_due_sample());
        probe.take_sample(0.52);
        probe.advance(50.0);
        let last = probe.take_sample(0.53);
        assert!(!probe.in_calibration());
        assert_eq!(last.pending[MIN_TEMP_OPTION], "31.0");
        assert!(last.pending["drift_calibration"].as_str().unwrap().starts_with("\n3400000.000000, -12.000000"));
        assert!(last.lines[0].starts_with("temperature_probe eddy: generated 9 2D polynomials"));
    }

    #[test]
    fn complete_needs_three_samples_and_abort_discards() {
        let mut probe = begin("60").unwrap();
        probe.take_sample(0.5);
        probe.take_sample(0.5);
        let outcome = probe.complete();
        assert_eq!(outcome.lines, ["temperature_probe eddy: calibration aborted"]);
        assert!(outcome.pending.is_empty());
        let mut probe = begin("60").unwrap();
        for _ in 0..3 {
            probe.take_sample(0.5);
        }
        assert!(probe.complete().pending.contains_key("drift_calibration"));
    }

    #[test]
    fn the_expansion_follows_the_drift_of_the_paper_test() {
        let mut probe = begin("60").unwrap();
        probe.take_sample(0.50);
        probe.take_sample(0.45);
        assert!((probe.status()["estimated_expansion"].as_f64().unwrap() - 0.05).abs() < 1e-9);
        probe.abort();
        assert_eq!(probe.status()["estimated_expansion"], 0.0);
    }

    #[test]
    fn saving_turns_the_compensation_on_only_with_a_table_and_a_z_temperature() {
        let mut probe = DriftProbe::default();
        let table = drift_options(31.0);
        probe.write(&table);
        assert_eq!(probe.status()["compensation_enabled"], false);
        probe.write(&probe.note_z_calibration().pending);
        assert_eq!(probe.status()["compensation_enabled"], true);
        assert_eq!(probe.settings()["drift_calibration_min_temp"], 31.0);
        assert!(probe.raw()["drift_calibration"].is_string());
    }

    #[test]
    fn the_polynomials_never_overlap() {
        let options = drift_options(31.0);
        let coefficients: Vec<Vec<f64>> = options["drift_calibration"]
            .as_str()
            .unwrap()
            .lines()
            .filter(|line| !line.is_empty())
            .map(|line| line.split(", ").map(|number| number.parse().unwrap()).collect())
            .collect();
        for temperature in 0..=120 {
            let x = f64::from(temperature);
            let heights: Vec<f64> = coefficients.iter().map(|c| c[0] + c[1] * x + c[2] * x * x).collect();
            assert!(heights.windows(2).all(|pair| pair[1] < pair[0]), "{temperature}");
        }
    }
}
