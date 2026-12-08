//! `[resonance_tester]` with an ADXL345: `ACCELEROMETER_QUERY`, `MEASURE_AXES_NOISE` and `SHAPER_CALIBRATE`. Source:
//! Klipper at f7e0207 (read 2026-12-07), cited as "rt l.<n>" for `klippy/extras/resonance_tester.py`, "sc l.<n>" for
//! `shaper_calibrate.py`, "ad l.<n>" for `adxl345.py`, "gc l.<n>" for `klippy/gcode.py`, "th l.<n>" for
//! `klippy/toolhead.py`. None of the three modules has a `get_status` (checked: no `def get_status`), so
//! `printer.objects.list` (`webhooks.py` `_handle_list`: only objects with `get_status`) does not name them and the
//! fake does not either. Everything measured is made up and marked "assumed"; the real run takes minutes, the fake
//! answers after `TEST_SECONDS` per axis (assumed).

use crate::gcode::CommandError;
use serde_json::{Map, Value, json};

pub const ACCEL_CHIP: &str = "adxl345";
const SECTION_TESTER: &str = "resonance_tester";
const SECTION_CHIP: &str = "adxl345";
/// Where the test moves the toolhead: the bed centre at 20 mm (assumed; `probe_points` is required by rt l.208-209).
pub const PROBE_POINT: [f64; 3] = [150.0, 150.0, 20.0];
/// Sweep of the test (rt l.76-77, 84-86: `min_freq` 5, `max_freq` 135, `hz_per_sec` 1).
const MIN_FREQ: f64 = 5.0;
const MAX_FREQ: f64 = 135.0;
const HZ_PER_SEC: f64 = 1.0;
/// Simulated seconds of one axis's test and of the fit of one shaper (assumed; Klipper needs minutes).
const TEST_SECONDS: f64 = 20.0;
const FIT_SECONDS: f64 = 1.0;
/// Where the SAVE_CONFIG hint of Klipper ends the command (rt l.501-505 multi-line `respond_info`).
const SAVE_CONFIG_HINT: &str =
    "// The SAVE_CONFIG command will update the printer config file\n// with these parameters and restart the printer.";
/// `MEAS_TIME` default of `MEASURE_AXES_NOISE` in seconds (rt l.509).
pub const DEFAULT_MEASUREMENT_SECONDS: f64 = 2.0;
/// ADXL345 scales (ad l.26-28): mm/s^2 per LSB.
const SCALE_XY: f64 = 0.003774 * 9.80665 * 1000.0;
const SCALE_Z: f64 = 0.003906 * 9.80665 * 1000.0;
/// What a resting chip reads in LSB (assumed: a little tilt and one g on Z).
const REST_LSB: [f64; 3] = [13.0, -8.0, 255.0];
/// Noise of the chip on an idle printer (assumed; Klipper's docs call 1..100 normal).
const NOISE: [f64; 3] = [12.350812, 9.874331, 27.118905];

/// The made-up result of one shaper's fit (assumed): frequency, remaining vibrations in per cent, smoothing and the
/// suggested `max_accel`.
struct Fit {
    name: &'static str,
    frequency: f64,
    vibrations: f64,
    smoothing: f64,
    max_accel: f64,
}

/// The shapers Klipper tries (sc l.16 `AUTOTUNE_SHAPERS`).
const SHAPER_COUNT: usize = 5;
/// Per axis, X then Y; the third shaper of each list is the recommended one (assumed: `mzv`, as in the brief).
const FITS: [[Fit; SHAPER_COUNT]; 2] = [
    [
        Fit { name: "zv", frequency: 59.8, vibrations: 6.7, smoothing: 0.056, max_accel: 8900.0 },
        Fit { name: "mzv", frequency: 53.8, vibrations: 1.3, smoothing: 0.132, max_accel: 4200.0 },
        Fit { name: "ei", frequency: 66.2, vibrations: 0.6, smoothing: 0.106, max_accel: 4900.0 },
        Fit { name: "2hump_ei", frequency: 88.0, vibrations: 0.0, smoothing: 0.098, max_accel: 5400.0 },
        Fit { name: "3hump_ei", frequency: 110.4, vibrations: 0.0, smoothing: 0.097, max_accel: 5500.0 },
    ],
    [
        Fit { name: "zv", frequency: 51.4, vibrations: 8.2, smoothing: 0.076, max_accel: 6100.0 },
        Fit { name: "mzv", frequency: 46.2, vibrations: 2.1, smoothing: 0.179, max_accel: 2700.0 },
        Fit { name: "ei", frequency: 57.0, vibrations: 1.0, smoothing: 0.143, max_accel: 3300.0 },
        Fit { name: "2hump_ei", frequency: 76.0, vibrations: 0.2, smoothing: 0.131, max_accel: 3700.0 },
        Fit { name: "3hump_ei", frequency: 95.2, vibrations: 0.0, smoothing: 0.130, max_accel: 3800.0 },
    ],
];
/// Index of the recommended shaper (`mzv`) in `FITS`.
const RECOMMENDED: usize = 1;

/// The sections in `configfile.settings`: the tester with its defaults (rt l.76-86, 207-210, 213-214; settings list
/// defaults too) and the chip (`cs_pin` is required, ad l.205/bus; the pin is made up).
pub fn config_sections() -> Map<String, Value> {
    Map::from_iter([
        (
            SECTION_TESTER.to_owned(),
            json!({
                "accel_chip": ACCEL_CHIP,
                "accel_chip_z": "",
                "probe_points": [PROBE_POINT],
                "move_speed": 50.0,
                "min_freq": MIN_FREQ,
                "max_freq": MAX_FREQ,
                "max_freq_z": 100.0,
                "accel_per_hz": 60.0,
                "accel_per_hz_z": 15.0,
                "hz_per_sec": HZ_PER_SEC,
                "sweeping_accel": 400.0,
                "sweeping_accel_z": 50.0,
                "sweeping_period": 1.2,
            }),
        ),
        (SECTION_CHIP.to_owned(), json!({ "cs_pin": "PB1", "rate": 3200, "axes_map": ["x", "y", "z"] })),
    ])
}

/// The chip commands are mux commands with the key `CHIP`; an unnamed `[adxl345]` is known by its name and by none
/// (ad l.111-134), so no `CHIP` means this chip.
fn check_chip(chip: Option<&str>) -> Result<(), CommandError> {
    match chip {
        Some(name) if name != SECTION_CHIP => Err(crate::printer::mux_error(name, "CHIP", &[SECTION_CHIP.to_owned()])),
        _ => Ok(()),
    }
}

/// `ACCELEROMETER_QUERY` (ad l.170-178): the last of the samples of one second, `%.6f`.
pub fn accelerometer_query(chip: Option<&str>) -> Result<String, CommandError> {
    check_chip(chip)?;
    let [x, y, z] = REST_LSB;
    Ok(format!("// accelerometer values (x, y, z): {:.6}, {:.6}, {:.6}", x * SCALE_XY, y * SCALE_XY, z * SCALE_Z))
}

/// `MEASURE_AXES_NOISE` (rt l.509-527): one line per chip; the chip measures the axes `xy` (rt l.215-216, one
/// `accel_chip`).
pub fn axes_noise() -> String {
    let [x, y, z] = NOISE;
    format!("// Axes noise for xy-axis accelerometer: {x:.6} (x), {y:.6} (y), {z:.6} (z)")
}

/// What `SHAPER_CALIBRATE` was asked, as the command line wrote it.
pub struct ShaperRequest<'a> {
    pub line: &'a str,
    pub axis: Option<&'a str>,
    pub chips: Option<&'a str>,
    pub max_smoothing: Option<&'a str>,
    pub name: Option<&'a str>,
}

/// What a finished `SHAPER_CALIBRATE` leaves behind.
#[derive(Debug, Default, PartialEq)]
pub struct ShaperOutcome {
    /// Console messages in order (each already with `// `; a multi-line message is one entry).
    pub console: Vec<String>,
    /// `configfile.set('input_shaper', ...)` (sc l.418-425): the recommended type and frequency of each axis.
    pub pending: Map<String, Value>,
    /// Simulated seconds the answer of the script waits.
    pub wait_seconds: f64,
    /// Where the toolhead ends (the probe point), `None` when the command moved nothing.
    pub moved_to: Option<[f64; 3]>,
}

/// `SHAPER_CALIBRATE` (rt l.447-507). The checks come in the source's order: `AXIS` (l.449-455), `CHIPS` (l.456,
/// `_parse_chips` l.370-380), `MAX_SMOOTHING` (l.458-459), `NAME` (l.461-463, `is_valid_name_suffix` l.531-532), then
/// the first move to the probe point (l.317, `manual_probe`/`toolhead.move`), which needs the axes homed. An axis
/// `Z` is not simulated (ignored). `homed` and `position` (`x y z e`) are the toolhead's.
pub fn shaper_calibrate(
    request: &ShaperRequest,
    homed: [bool; 3],
    position: [f64; 4],
    default_suffix: &str,
) -> Result<ShaperOutcome, CommandError> {
    let axes: Vec<usize> = match request.axis.filter(|axis| !axis.is_empty()) {
        None => vec![0, 1],
        Some(axis) => match axis.to_ascii_lowercase().as_str() {
            "x" => vec![0],
            "y" => vec![1],
            "z" => return Ok(ShaperOutcome::default()),
            _ => return Err(CommandError::new(format!("Unsupported axis '{axis}'"))),
        },
    };
    for chip in request.chips.iter().flat_map(|chips| chips.split(',')) {
        if chip.trim() != SECTION_CHIP {
            return Err(CommandError::new(format!("Name '{chip}' is not valid for CHIPS parameter")));
        }
    }
    if let Some(text) = request.max_smoothing {
        crate::gcode::float_param(request.line, "MAX_SMOOTHING", text, crate::gcode::Bound::Min(0.05))?;
    }
    let suffix = request.name.unwrap_or(default_suffix);
    if !suffix.replace(['-', '_'], "").chars().all(char::is_alphanumeric) || suffix.is_empty() {
        return Err(CommandError::new("Invalid NAME parameter"));
    }
    check_reachable(homed, position)?;

    let mut outcome = ShaperOutcome { moved_to: Some(PROBE_POINT), ..ShaperOutcome::default() };
    for &axis in &axes {
        if axes.len() > 1 {
            outcome.console.push(format!("// Testing axis {}", axis_name(axis)));
        }
        outcome.console.extend(test_frequency_lines());
        outcome.wait_seconds += TEST_SECONDS;
    }
    for &axis in &axes {
        calculation_lines(axis, suffix, &mut outcome);
    }
    outcome.console.push(SAVE_CONFIG_HINT.to_owned());
    Ok(outcome)
}

fn axis_name(axis: usize) -> &'static str {
    ["x", "y"][axis]
}

/// The move to the probe point (rt l.317 `toolhead.manual_move`): an axis that has to move and is not homed fails in
/// the kinematics (`corexy.py` l.62-70) with `Must home axis first` and the end position (th l.62-65).
fn check_reachable(homed: [bool; 3], position: [f64; 4]) -> Result<(), CommandError> {
    let needs_home = (0..3).any(|axis| !homed[axis] && (PROBE_POINT[axis] - position[axis]).abs() > f64::EPSILON);
    if needs_home {
        let [x, y, z] = PROBE_POINT;
        return Err(CommandError::new(format!("Must home axis first: {x:.3} {y:.3} {z:.3} [{:.3}]", position[3])));
    }
    Ok(())
}

/// `Testing frequency N Hz` (rt l.326-328): printed when the whole Hz of the sweep passes a new one. The sweep is that
/// of `VibrationPulseTestGenerator.gen_test` (rt l.102-117).
fn test_frequency_lines() -> Vec<String> {
    let mut lines = Vec::new();
    let mut last_frequency = 0.0_f64;
    let mut frequency = MIN_FREQ;
    while frequency <= MAX_FREQ + 0.000001 {
        if frequency.floor() > last_frequency.floor() {
            lines.push(format!("// Testing frequency {frequency:.0} Hz"));
        }
        last_frequency = frequency;
        let half_period = 0.25 / frequency;
        frequency += 2.0 * half_period * HZ_PER_SEC;
    }
    lines
}

/// The part after the tests (rt l.469-499): the fit of each shaper, the recommendation, the saved parameters.
fn calculation_lines(axis: usize, suffix: &str, outcome: &mut ShaperOutcome) {
    let name = axis_name(axis);
    outcome.console.push(format!("// Calculating the best input shaper parameters for {name} axis"));
    for fit in &FITS[axis] {
        // "Wait for calculations.." comes every 5 s while a fit runs (sc l.107-109); assumed: one per fit.
        outcome.console.push("// Wait for calculations..".to_owned());
        outcome.console.push(format!(
            "// Fitted shaper '{}' frequency = {:.1} Hz (vibrations = {:.1}%, smoothing ~= {:.3})",
            fit.name, fit.frequency, fit.vibrations, fit.smoothing
        ));
        outcome.console.push(format!(
            "// To avoid too much smoothing with '{}', suggested max_accel <= {:.0} mm/sec^2",
            fit.name, fit.max_accel
        ));
        outcome.wait_seconds += FIT_SECONDS;
    }
    let best = &FITS[axis][RECOMMENDED];
    outcome.console.push(format!(
        "// Recommended shaper_type_{name} = {}, shaper_freq_{name} = {:.1} Hz",
        best.name, best.frequency
    ));
    outcome.pending.insert(format!("shaper_type_{name}"), json!(best.name));
    outcome.pending.insert(format!("shaper_freq_{name}"), json!(format!("{:.1}", best.frequency)));
    // The CSV file goes to /tmp (rt l.522-523 `get_filename`).
    outcome
        .console
        .push(format!("// Shaper calibration data written to /tmp/calibration_data_{name}_{suffix}.csv file"));
}

/// `time.strftime("%Y%m%d_%H%M%S")` (rt l.461) for `unix_seconds`, in UTC (Klipper uses local time; assumed).
pub fn default_name_suffix(unix_seconds: u64) -> String {
    let days = (unix_seconds / 86_400) as i64;
    let seconds = unix_seconds % 86_400;
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}_{:02}{:02}{:02}", seconds / 3_600, seconds % 3_600 / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(axis: Option<&str>) -> ShaperRequest<'_> {
        ShaperRequest { line: "SHAPER_CALIBRATE", axis, chips: None, max_smoothing: None, name: Some("test") }
    }

    const HOMED: [bool; 3] = [true; 3];
    const AT_REST: [f64; 4] = [10.0, 10.0, 10.0, 0.0];

    #[test]
    fn both_axes_run_in_klippers_order_and_end_with_the_save_config_hint() {
        let outcome = shaper_calibrate(&request(None), HOMED, AT_REST, "x").unwrap();
        let console = &outcome.console;
        assert_eq!(console[0], "// Testing axis x");
        assert_eq!(console[1], "// Testing frequency 5 Hz");
        let second_axis = console.iter().position(|line| line == "// Testing axis y").unwrap();
        assert!(second_axis > 100, "a whole sweep sits between the axes");
        let calculating = console.iter().position(|line| line.contains("input shaper parameters for x")).unwrap();
        assert!(calculating > second_axis, "all tests run before the calculations");
        assert_eq!(console.iter().filter(|line| line.contains("Fitted shaper")).count(), 2 * SHAPER_COUNT);
        assert!(console.contains(&"// Recommended shaper_type_x = mzv, shaper_freq_x = 53.8 Hz".to_owned()));
        assert!(
            console.contains(&"// Shaper calibration data written to /tmp/calibration_data_y_test.csv file".to_owned())
        );
        assert!(
            console
                .last()
                .unwrap()
                .starts_with("// The SAVE_CONFIG command will update the printer config file\n// with")
        );
        assert_eq!(outcome.pending["shaper_type_y"], "mzv");
        assert_eq!(outcome.pending["shaper_freq_y"], "46.2");
        assert_eq!(outcome.moved_to, Some(PROBE_POINT));
    }

    #[test]
    fn one_axis_prints_no_axis_heading_and_fits_every_shaper() {
        let outcome = shaper_calibrate(&request(Some("y")), HOMED, AT_REST, "x").unwrap();
        assert!(!outcome.console.iter().any(|line| line.contains("Testing axis")));
        assert!(
            outcome.console.contains(
                &"// Fitted shaper 'zv' frequency = 51.4 Hz (vibrations = 8.2%, smoothing ~= 0.076)".to_owned()
            )
        );
        assert!(
            outcome
                .console
                .contains(&"// To avoid too much smoothing with 'zv', suggested max_accel <= 6100 mm/sec^2".to_owned())
        );
        assert!(!outcome.pending.contains_key("shaper_type_x"));
        let sweep: Vec<_> = outcome.console.iter().filter(|line| line.contains("Testing frequency")).collect();
        assert_eq!(sweep.first().unwrap().as_str(), "// Testing frequency 5 Hz");
        assert!(sweep.last().unwrap().ends_with("135 Hz") || sweep.last().unwrap().ends_with("134 Hz"));
    }

    #[test]
    fn unhomed_axes_fail_like_the_kinematics_and_bad_arguments_before_that() {
        let error = shaper_calibrate(&request(None), [false; 3], AT_REST, "x").unwrap_err();
        assert_eq!(error.message(), "Must home axis first: 150.000 150.000 20.000 [0.000]");
        let error = shaper_calibrate(&request(Some("q")), [false; 3], AT_REST, "x").unwrap_err();
        assert_eq!(error.message(), "Unsupported axis 'q'");
        let bad_name = ShaperRequest { name: Some("a b"), ..request(None) };
        assert_eq!(
            shaper_calibrate(&bad_name, [false; 3], AT_REST, "x").unwrap_err().message(),
            "Invalid NAME parameter"
        );
        let bad_chip = ShaperRequest { chips: Some("lis2dw"), ..request(None) };
        assert_eq!(
            shaper_calibrate(&bad_chip, HOMED, AT_REST, "x").unwrap_err().message(),
            "Name 'lis2dw' is not valid for CHIPS parameter"
        );
        let low = ShaperRequest { max_smoothing: Some("0.01"), ..request(None) };
        assert!(
            shaper_calibrate(&low, HOMED, AT_REST, "x")
                .unwrap_err()
                .message()
                .ends_with("MAX_SMOOTHING must have minimum of 0.05")
        );
    }

    #[test]
    fn the_chip_commands_answer_in_klippers_format() {
        assert!(accelerometer_query(None).unwrap().starts_with("// accelerometer values (x, y, z): 481."));
        assert!(accelerometer_query(Some("adxl345")).is_ok());
        assert_eq!(
            accelerometer_query(Some("other")).unwrap_err().message(),
            "The value 'other' is not valid for CHIP. Options: 'adxl345'"
        );
        assert_eq!(axes_noise(), "// Axes noise for xy-axis accelerometer: 12.350812 (x), 9.874331 (y), 27.118905 (z)");
    }

    #[test]
    fn the_default_name_is_a_timestamp() {
        assert_eq!(default_name_suffix(0), "19700101_000000");
        assert_eq!(default_name_suffix(1_796_600_000), "20261206_233320");
    }
}
