//! `[load_cell_probe]` with an HX711: the load cell commands and the state behind them. Source: Klipper at f7e0207
//! (read 2026-12-07), cited as "lc l.<n>" for `klippy/extras/load_cell.py`, "lp l.<n>" for `load_cell_probe.py`, "hx l.<n>"
//! for `hx71x.py`, "gc l.<n>" for `klippy/gcode.py`. The section registers the object `probe` only (lp l.708): its
//! status is the probe's, the load cell's (lc l.523-531) and the last tap's (lp l.458-462). `QUERY_PROBE` has no
//! endstop to ask (lp l.693 `ProbeCommandHelper(config, self)`). All measurements are made up ("assumed"): the sensor
//! reads `REST_COUNTS` without load and `TRUE_COUNTS_PER_GRAM` per gram with one, and a load the user states is taken as
//! applied exactly.

use crate::gcode::{CommandError, int_param};
use serde_json::{Map, Value, json};

pub const SECTION: &str = "load_cell_probe";
/// `get_range` of the HX711 (hx l.93-94).
const RANGE_MAX: f64 = 8_388_607.0;
const RANGE_MIN: f64 = -8_388_608.0;
/// `sample_rate` default of the HX711 (hx l.158-163).
const SAMPLE_RATE: f64 = 80.0;
/// What the sensor reads without load, and per gram (assumed; a capacity of about 6 kg).
const REST_COUNTS: f64 = 21_700.0;
const TRUE_COUNTS_PER_GRAM: f64 = 1410.0;
/// The values of a calibrated printer at the start (assumed): `counts_per_gram` is a little off the true value.
const CONFIGURED_COUNTS_PER_GRAM: f64 = 1408.25;
const CONFIGURED_TARE_COUNTS: i64 = 21_700;
/// Spread of the idle readings in counts and the number of different values in 10 s (assumed).
const NOISE_COUNTS: f64 = 60.0;
const UNIQUE_VALUES: usize = 37;
const DIAGNOSTIC_SECONDS: f64 = 10.0;
/// One second of averaging (lc l.467-482 `avg_counts`).
const AVERAGE_SECONDS: f64 = 1.0;
/// Seconds one test tap takes: a second until it is detected (assumed) plus the pause of lp l.648-649.
const TAP_SECONDS: f64 = 1.2;

/// What a command answers and how long the answer of its script waits.
#[derive(Debug, Default, PartialEq)]
pub struct Reply {
    pub console: Vec<String>,
    pub wait_seconds: f64,
    /// Options for the section `SECTION` that wait for `SAVE_CONFIG` (`configfile.set`, lc l.435-451).
    pub pending: Option<Map<String, Value>>,
}

impl Reply {
    fn lines(console: Vec<String>, wait_seconds: f64) -> Self {
        Self { console, wait_seconds, pending: None }
    }
}

/// The interactive calibration (lc l.150-262): the tare and the counts per gram found so far.
#[derive(Debug, Clone, Default)]
struct Guided {
    tare_counts: Option<f64>,
    counts_per_gram: Option<f64>,
    tare_percent: f64,
}

#[derive(Debug, Clone)]
pub struct LoadCell {
    configured: Option<(f64, i64)>,
    counts_per_gram: Option<f64>,
    reference_tare_counts: Option<i64>,
    tare_counts: Option<i64>,
    guided: Option<Guided>,
}

fn percent(counts: f64) -> f64 {
    counts / RANGE_MAX * 100.0
}

/// A message of several lines as `respond_info` sends it: one message, every line behind `// ` (gc l.250-254).
fn message(lines: &[&str]) -> String {
    format!("// {}", lines.join("\n// "))
}

impl LoadCell {
    /// `fresh`: the file holds neither `counts_per_gram` nor `reference_tare_counts` (lc l.384-388 read both as None).
    pub fn new(fresh: bool) -> Self {
        let configured = (!fresh).then_some((CONFIGURED_COUNTS_PER_GRAM, CONFIGURED_TARE_COUNTS));
        Self {
            configured,
            counts_per_gram: configured.map(|(per_gram, _)| per_gram),
            reference_tare_counts: configured.map(|(_, tare)| tare),
            // The tare starts at the reference (lc l.388).
            tare_counts: configured.map(|(_, tare)| tare),
            guided: None,
        }
    }

    pub fn is_calibrated(&self) -> bool {
        self.counts_per_gram.is_some() && self.reference_tare_counts.is_some()
    }

    pub fn is_calibrating(&self) -> bool {
        self.guided.is_some()
    }

    /// The options of `[load_cell_probe]` in `configfile.settings` that belong to the sensor (lp l.640-690, lc l.384-390).
    pub fn settings(&self) -> Map<String, Value> {
        let mut section = Map::from_iter([
            ("sensor_type".to_owned(), json!("hx711")),
            ("dout_pin".to_owned(), json!("PD1")),
            ("sclk_pin".to_owned(), json!("PD0")),
            ("sample_rate".to_owned(), json!(SAMPLE_RATE)),
            ("gain".to_owned(), json!("A-128")),
        ]);
        if let Some((counts_per_gram, tare_counts)) = self.configured {
            section.insert("counts_per_gram".to_owned(), json!(counts_per_gram));
            section.insert("reference_tare_counts".to_owned(), json!(tare_counts));
        }
        section
    }

    /// What the object `probe` adds to the probe's own status: the load cell (lc l.523-531) and the last tap (lp l.458-462).
    pub fn status(&self) -> Map<String, Value> {
        let mut status = Map::new();
        if self.is_calibrated() && self.tare_counts.is_some() {
            // Averages of the last half second (lc l.493-500); the scatter is assumed.
            status.insert("force_g".to_owned(), json!(0.0));
            status.insert("min_force_g".to_owned(), json!(-0.1));
            status.insert("max_force_g".to_owned(), json!(0.1));
        }
        status.insert("is_calibrated".to_owned(), json!(self.is_calibrated()));
        status.insert("counts_per_gram".to_owned(), json!(self.counts_per_gram));
        status.insert("reference_tare_counts".to_owned(), json!(self.reference_tare_counts));
        status.insert("tare_counts".to_owned(), json!(self.tare_counts));
        status.insert("errors".to_owned(), json!(0));
        status.insert("overflows".to_owned(), json!(0));
        status.insert("sample_rate".to_owned(), json!(SAMPLE_RATE));
        status.insert("last_z_result".to_owned(), Value::Null);
        status.insert("is_last_tap_valid".to_owned(), json!(false));
        status
    }

    /// `LOAD_CELL_TARE` (lc l.86-92).
    pub fn tare(&mut self) -> Reply {
        self.tare_counts = Some(REST_COUNTS as i64);
        Reply::lines(
            vec![format!("// Load cell tare value: {:.2}% ({})", percent(REST_COUNTS), REST_COUNTS as i64)],
            AVERAGE_SECONDS,
        )
    }

    /// `LOAD_CELL_READ` (lc l.98-108): `---.-g` while the cell is not calibrated and tared.
    pub fn read(&self) -> Reply {
        let percent = percent(REST_COUNTS);
        let line = match (self.is_calibrated(), self.tare_counts, self.counts_per_gram) {
            (true, Some(tare), Some(per_gram)) => {
                format!("// {:.1}g ({percent:.2}%)", (REST_COUNTS - tare as f64) / per_gram)
            }
            _ => format!("// ---.-g ({percent:.2}%)"),
        };
        Reply::lines(vec![line], AVERAGE_SECONDS)
    }

    /// `LOAD_CELL_DIAGNOSTIC` (lc l.110-147): ten seconds of samples without errors or saturation (assumed).
    pub fn diagnostic(&self) -> Reply {
        let samples = (DIAGNOSTIC_SECONDS * SAMPLE_RATE) as usize;
        let (minimum, maximum) = (percent(REST_COUNTS - NOISE_COUNTS), percent(REST_COUNTS + NOISE_COUNTS));
        Reply::lines(
            vec![
                "// Collecting load cell data for 10 seconds...".to_owned(),
                "// Sensor reported no errors".to_owned(),
                format!("// Samples Collected: {samples}"),
                format!("// Measured samples per second: {SAMPLE_RATE:.1}, configured: {SAMPLE_RATE:.1}"),
                format!("// Good samples: {samples}, Saturated samples: 0, Unique values: {UNIQUE_VALUES}"),
                format!("// Sample range: [{minimum:.2}% to {maximum:.2}%]"),
                format!("// Sample range / sensor capacity: {:.5}%", (maximum - minimum) / 2.0),
            ],
            DIAGNOSTIC_SECONDS,
        )
    }

    /// `LOAD_CELL_CALIBRATE` (lc l.94-96, 150-182): registers `TARE`, `CALIBRATE`, `ACCEPT` and `ABORT`, which only
    /// exist until the tool ends; a second start fails on the registered `TARE` (lc l.165-171).
    pub fn start_calibration(&mut self) -> Result<Reply, CommandError> {
        if self.guided.is_some() {
            return Err(CommandError::new("Already Calibrating a Load Cell. Use ABORT to quit."));
        }
        self.guided = Some(Guided::default());
        Ok(Reply::lines(
            vec![message(&[
                "Starting load cell calibration.",
                "1.) Remove all load and run TARE.",
                "2.) Apply a known load, run CALIBRATE GRAMS=nnn.",
                "Complete calibration with the ACCEPT command.",
                "Use the ABORT command to quit.",
            ])],
            0.0,
        ))
    }

    /// `TARE` of the tool (lc l.220-233): a new tare needs a new calibration.
    pub fn guided_tare(&mut self) -> Option<Reply> {
        let guided = self.guided.as_mut()?;
        guided.tare_counts = Some(REST_COUNTS);
        guided.counts_per_gram = None;
        guided.tare_percent = percent(REST_COUNTS);
        // The source's string continues over a line with 25 spaces of indent (lc l.231-232).
        let apply =
            format!("Now apply a known force to the load cell and enter{}the force value with:", " ".repeat(26));
        Some(Reply::lines(
            vec![
                format!("// Load cell tare value: {:.2}% ({})", guided.tare_percent, REST_COUNTS as i64),
                message(&[&apply, "CALIBRATE GRAMS=nnn"]),
            ],
            AVERAGE_SECONDS,
        ))
    }

    /// `CALIBRATE GRAMS=` (lc l.235-274): the checks come after the line with the values.
    pub fn guided_calibrate(&mut self, line: &str, grams: Option<&str>) -> Option<Result<Reply, CommandError>> {
        let guided = self.guided.as_mut()?;
        let Some(tare_counts) = guided.tare_counts else {
            return Some(Ok(Reply::lines(vec!["// You must use TARE first.".to_owned()], 0.0)));
        };
        Some(calibrate_step(guided, tare_counts, line, grams))
    }

    /// `ACCEPT` (lc l.193-218): ends the tool; an incomplete calibration says so and then fails in `set_calibration`.
    pub fn accept(&mut self) -> Option<Result<Reply, CommandError>> {
        let guided = self.guided.take()?;
        let mut console = Vec::new();
        if guided.counts_per_gram.is_none() || guided.tare_counts.is_none() {
            console.push("// Calibration process is incomplete, aborting".to_owned());
        }
        let Some(counts_per_gram) = guided.counts_per_gram.filter(|per_gram| per_gram.abs() >= 1.0) else {
            return Some(Err(CommandError::new("Invalid counts per gram value"))); // lc l.436-438
        };
        let Some(tare_counts) = guided.tare_counts else {
            return Some(Err(CommandError::new("Missing tare counts"))); // lc l.439-440
        };
        let tare_counts = tare_counts as i64;
        self.counts_per_gram = Some(counts_per_gram);
        self.reference_tare_counts = Some(tare_counts);
        self.tare_counts = Some(tare_counts);
        console.push(message(&[
            "Load cell calibration settings:",
            "",
            &format!("counts_per_gram: {counts_per_gram:.6}"),
            &format!("reference_tare_counts: {tare_counts}"),
            "",
            "The SAVE_CONFIG command will update the printer config file with the above and restart the printer.",
        ]));
        let pending = Map::from_iter([
            ("counts_per_gram".to_owned(), json!(format!("{counts_per_gram:.5}"))),
            ("reference_tare_counts".to_owned(), json!(format!("{tare_counts}"))),
        ]);
        Some(Ok(Reply { console, wait_seconds: 0.0, pending: Some(pending) }))
    }

    /// `ABORT` of the tool (lc l.212-214).
    pub fn abort(&mut self) -> Option<Reply> {
        self.guided.take()?;
        Some(Reply::lines(vec!["// Load cell calibration aborted".to_owned()], 0.0))
    }

    /// `LOAD_CELL_TEST_TAP [TAPS=] [TIMEOUT=]` (lp l.637-650): every tap is detected after about a second (assumed).
    pub fn test_tap(line: &str, taps: Option<&str>, timeout: Option<&str>) -> Result<Reply, CommandError> {
        let taps = match taps {
            Some(text) => {
                let taps = int_param(line, "TAPS", text, 1)?;
                if taps > 10 {
                    return Err(CommandError::new(format!("Error on '{line}': TAPS must have maximum of 10")));
                }
                taps
            }
            None => 3,
        };
        if let Some(text) = timeout {
            crate::gcode::float_param(line, "TIMEOUT", text, crate::gcode::Bound::Min(1.0))?;
            if text.parse::<f64>().is_ok_and(|timeout| timeout > 120.0) {
                return Err(CommandError::new(format!("Error on '{line}': TIMEOUT must have maximum of 120.0")));
            }
        }
        let mut console = vec![format!("// Tap the load cell {taps} times:")];
        console.extend((0..taps).map(|_| "// Tap Detected!".to_owned()));
        console.push(format!("// Test complete, {taps} taps detected"));
        Ok(Reply::lines(console, taps as f64 * TAP_SECONDS))
    }
}

fn calibrate_step(
    guided: &mut Guided,
    tare_counts: f64,
    line: &str,
    grams: Option<&str>,
) -> Result<Reply, CommandError> {
    let text = grams.ok_or_else(|| CommandError::new(format!("Error on '{line}': missing GRAMS")))?;
    let grams = crate::gcode::float_param(line, "GRAMS", text, crate::gcode::Bound::Min(50.0))?;
    if grams > 25_000.0 {
        return Err(CommandError::new(format!("Error on '{line}': GRAMS must have maximum of 25000.0")));
    }
    let calibration_counts = REST_COUNTS + grams * TRUE_COUNTS_PER_GRAM;
    let calibration_percent = percent(calibration_counts);
    let counts_per_gram = ((tare_counts - calibration_counts).trunc().abs()) / grams;
    let capacity_kg = ((RANGE_MAX - tare_counts.abs()) / counts_per_gram).trunc() / 1000.0;
    // The source's string continues over a line with 12 spaces of indent (lc l.244-245).
    let mut console = vec![format!(
        "// Calibration value: {calibration_percent:.2}% ({}), Counts/gram: {counts_per_gram:.5}, {}Total capacity: +/- {capacity_kg:.2}Kg",
        calibration_counts as i64,
        " ".repeat(12)
    )];
    let failure = if calibration_counts >= RANGE_MAX || calibration_counts <= RANGE_MIN {
        Some("ERROR: Sensor is saturated with too much load!\nUse less force to calibrate the load cell.")
    } else if calibration_counts == tare_counts {
        Some(
            "ERROR: Tare and Calibration readings are the same!\nCheck wiring and validate sensor with READ_LOAD_CELL command.",
        )
    } else if (calibration_percent - guided.tare_percent).abs() < 1.0 {
        Some(
            "ERROR: Tare and Calibration readings are less than 1% different!\nUse more force when calibrating or a higher sensor gain.",
        )
    } else {
        None
    };
    if let Some(failure) = failure {
        // The line with the values comes before the error.
        return Err(CommandError::new(format!("{}\n{failure}", console.remove(0))));
    }
    guided.counts_per_gram = Some(counts_per_gram);
    if capacity_kg < 1.0 {
        console.push(message(&[
            "WARNING: Load cell capacity is less than 1kg!",
            "Check wiring and consider using a lower sensor gain.",
        ]));
    }
    if capacity_kg > 25.0 {
        console.push(message(&[
            "WARNING: Load cell capacity is more than 25Kg!",
            "Check wiring and consider using a higher sensor gain.",
        ]));
    }
    console.push("// Accept calibration with the ACCEPT command.".to_owned());
    Ok(Reply::lines(console, AVERAGE_SECONDS))
}

/// The help texts of the commands the section registers (`printer.gcode.help`): the four of the cell (lc l.69-84), the
/// test tap (lp l.632-635) and, while the tool runs, its four (lc l.173-181).
pub fn help_commands(calibrating: bool) -> Vec<(&'static str, &'static str)> {
    let mut commands = vec![
        ("LOAD_CELL_TARE", "Set the Zero point of the load cell"),
        ("LOAD_CELL_CALIBRATE", "Start interactive calibration tool"),
        ("LOAD_CELL_READ", "Take a reading from the load cell"),
        ("LOAD_CELL_DIAGNOSTIC", "Check the health of the load cell"),
        ("LOAD_CELL_TEST_TAP", "Tap the load cell probe to verify operation"),
    ];
    if calibrating {
        commands.extend([
            ("ABORT", "Abort load cell calibration tool"),
            ("ACCEPT", "Accept calibration results and apply to load cell"),
            ("TARE", "Tare the load cell"),
            ("CALIBRATE", "Enter the load cell value in grams"),
        ]);
    }
    commands
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_calibrated_cell_reads_grams_and_a_fresh_one_does_not() {
        assert_eq!(LoadCell::new(false).read().console, ["// 0.0g (0.26%)"]);
        assert_eq!(LoadCell::new(true).read().console, ["// ---.-g (0.26%)"]);
        assert!(LoadCell::new(false).status()["force_g"] == json!(0.0));
        let fresh = LoadCell::new(true).status();
        assert_eq!(fresh["is_calibrated"], false);
        assert!(fresh["counts_per_gram"].is_null() && fresh.get("force_g").is_none());
    }

    #[test]
    fn tare_and_diagnostic_answer_in_klippers_words() {
        assert_eq!(LoadCell::new(false).tare().console, ["// Load cell tare value: 0.26% (21700)"]);
        let diagnostic = LoadCell::new(false).diagnostic();
        assert_eq!(diagnostic.wait_seconds, 10.0);
        assert_eq!(diagnostic.console[0], "// Collecting load cell data for 10 seconds...");
        assert_eq!(diagnostic.console[2], "// Samples Collected: 800");
        assert_eq!(diagnostic.console[4], "// Good samples: 800, Saturated samples: 0, Unique values: 37");
        assert!(diagnostic.console[6].starts_with("// Sample range / sensor capacity: 0.00"));
    }

    #[test]
    fn the_tool_walks_tare_calibrate_accept_and_leaves_the_values_pending() {
        let mut cell = LoadCell::new(true);
        assert!(!cell.is_calibrating() && cell.guided_tare().is_none() && cell.accept().is_none());
        let start = cell.start_calibration().unwrap();
        assert!(
            start.console[0].starts_with("// Starting load cell calibration.\n// 1.) Remove all load and run TARE.\n")
        );
        assert_eq!(
            cell.start_calibration().unwrap_err().message(),
            "Already Calibrating a Load Cell. Use ABORT to quit."
        );
        assert_eq!(
            cell.guided_calibrate("CALIBRATE GRAMS=500", Some("500")).unwrap().unwrap().console,
            ["// You must use TARE first."]
        );

        let tare = cell.guided_tare().unwrap();
        assert_eq!(tare.console[0], "// Load cell tare value: 0.26% (21700)");
        assert!(tare.console[1].ends_with("the force value with:\n// CALIBRATE GRAMS=nnn"));
        let calibrate = cell.guided_calibrate("CALIBRATE GRAMS=500", Some("500")).unwrap().unwrap();
        assert!(
            calibrate.console[0].starts_with("// Calibration value: 8.66% (726700), Counts/gram: 1410.00000, "),
            "{:?}",
            calibrate.console
        );
        assert!(calibrate.console[0].ends_with("Total capacity: +/- 5.93Kg"));
        assert_eq!(calibrate.console[1], "// Accept calibration with the ACCEPT command.");

        let accepted = cell.accept().unwrap().unwrap();
        assert!(
            accepted.console[0]
                .contains("counts_per_gram: 1410.000000\n// reference_tare_counts: 21700\n// \n// The SAVE_CONFIG")
        );
        let pending = accepted.pending.unwrap();
        assert_eq!(
            (pending["counts_per_gram"].clone(), pending["reference_tare_counts"].clone()),
            (json!("1410.00000"), json!("21700"))
        );
        assert!(cell.is_calibrated() && !cell.is_calibrating());
        assert_eq!(cell.status()["reference_tare_counts"], 21700);
    }

    #[test]
    fn the_checks_of_the_tool_quote_klipper() {
        let mut cell = LoadCell::new(true);
        cell.start_calibration().unwrap();
        cell.guided_tare();
        let line = "CALIBRATE GRAMS=50";
        assert_eq!(
            cell.guided_calibrate(line, None).unwrap().unwrap_err().message(),
            "Error on 'CALIBRATE GRAMS=50': missing GRAMS"
        );
        assert_eq!(
            cell.guided_calibrate(line, Some("49")).unwrap().unwrap_err().message(),
            "Error on 'CALIBRATE GRAMS=50': GRAMS must have minimum of 50.0"
        );
        let error = cell.guided_calibrate(line, Some("6000")).unwrap().unwrap_err();
        assert!(error.message().contains("ERROR: Sensor is saturated with too much load!"), "{}", error.message());
        assert_eq!(
            cell.guided_calibrate(line, Some("30000")).unwrap().unwrap_err().message(),
            "Error on 'CALIBRATE GRAMS=50': GRAMS must have maximum of 25000.0"
        );
        let error = cell.guided_calibrate(line, Some("50")).unwrap().unwrap_err();
        assert!(error.message().contains("Calibration value: 1.10% (92200)"), "{}", error.message());
        assert!(error.message().contains("ERROR: Tare and Calibration readings are less than 1% different!"));
    }

    #[test]
    fn accepting_without_a_calibration_fails_after_saying_so_and_abort_ends_the_tool() {
        let mut cell = LoadCell::new(true);
        cell.start_calibration().unwrap();
        assert_eq!(cell.accept().unwrap().unwrap_err().message(), "Invalid counts per gram value");
        assert!(!cell.is_calibrating(), "the commands are gone either way");
        cell.start_calibration().unwrap();
        assert_eq!(cell.abort().unwrap().console, ["// Load cell calibration aborted"]);
        assert!(cell.abort().is_none());
    }

    #[test]
    fn the_test_tap_counts_its_taps_and_checks_its_bounds() {
        let reply = LoadCell::test_tap("LOAD_CELL_TEST_TAP", None, None).unwrap();
        assert_eq!(reply.console.first().unwrap(), "// Tap the load cell 3 times:");
        assert_eq!(reply.console.iter().filter(|line| *line == "// Tap Detected!").count(), 3);
        assert_eq!(reply.console.last().unwrap(), "// Test complete, 3 taps detected");
        assert!((reply.wait_seconds - 3.6).abs() < 1e-9);
        assert!(
            LoadCell::test_tap("L", Some("11"), None).unwrap_err().message().ends_with("TAPS must have maximum of 10")
        );
        assert!(
            LoadCell::test_tap("L", Some("0"), None).unwrap_err().message().ends_with("TAPS must have minimum of 1")
        );
        assert!(
            LoadCell::test_tap("L", None, Some("0.5"))
                .unwrap_err()
                .message()
                .ends_with("TIMEOUT must have minimum of 1.0")
        );
        assert!(
            LoadCell::test_tap("L", None, Some("121"))
                .unwrap_err()
                .message()
                .ends_with("TIMEOUT must have maximum of 120.0")
        );
    }

    #[test]
    fn the_help_lists_the_tool_commands_only_while_it_runs() {
        assert!(!help_commands(false).iter().any(|(name, _)| *name == "TARE"));
        assert!(
            help_commands(true).iter().any(|(name, text)| *name == "ACCEPT" && text.starts_with("Accept calibration"))
        );
    }
}
