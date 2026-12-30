//! Display text formats (durations, lengths, weights, time of day, names). Every quantity the UI shows goes through
//! here; the functions below name each kind of value and how it fits its place (width, precision, unit).

mod duration;
mod quantity;

use chrono::{DateTime, Datelike, Local, TimeZone};
use duration::{MINUTE, SECOND, duration_in};
use quantity::{Fit, LENGTH, WEIGHT, fixed, quantity, quantity_pair};
use sailhand_core::domain::temperature_limits::BarReading;

/// Print times and estimates to the second: `45 s`, `12 m 05 s`, `2 h 07 m`, `1 d 03 h`.
pub fn duration(seconds: f64) -> String {
    duration_in(seconds, &SECOND)
}

/// Time left of the running print, on the print page and in the status bar, and until a timer of a pause runs out:
/// `45 s`, `12 m`, `2 h 07 m`, `1 d 03 h`; seconds only in the last minute (Frank, 2026-11-27).
pub fn countdown(seconds: f64) -> String {
    duration::countdown(seconds)
}

/// Whole minutes, for the time axis of a chart (`5 m`, `1 h 30 m`).
pub fn duration_minutes(seconds: f64) -> String {
    duration_in(seconds, &MINUTE)
}

/// Filament of a print: tenths of a metre show the progress (`0.4 m`, `12.3 m`).
const FILAMENT_LENGTH: Fit = Fit::width(4, 100.0);

/// Filament length of a print, e.g. `12.3 m`.
pub fn filament_length(millimetres: f64) -> String {
    quantity(millimetres.max(0.0), LENGTH, FILAMENT_LENGTH)
}

/// Filament weight: a decimal only below 10 g.
const FILAMENT_WEIGHT: Fit = Fit { width: 4, significant: 2, resolution: 0.1 };

/// Filament weight; a decimal only below 10 g (`4.6 g`, `742 g`, `12 kg`).
pub fn filament_weight(grams: f64) -> String {
    quantity(grams.max(0.0), WEIGHT, FILAMENT_WEIGHT)
}

/// Filament weight a print needs of what is left on its spool, e.g. `12 / 54 g`.
pub fn filament_weight_of(needed_grams: f64, left_grams: f64) -> String {
    quantity_pair(needed_grams.max(0.0), left_grams.max(0.0), WEIGHT, FILAMENT_WEIGHT)
}

/// A number as Klipper writes it with a real minus sign, a span of two numbers with a dash; other text as it is:
/// `−0.050`, `0.050–7.100`.
pub fn typographic(text: &str) -> String {
    let is_number = |text: &str| text.parse::<f64>().is_ok();
    match text.split_once('-') {
        Some(("", digits)) if digits.starts_with(|first: char| first.is_ascii_digit()) => format!("−{digits}"),
        Some((low, high)) if is_number(low) && is_number(high) => format!("{low}–{high}"),
        _ => text.to_owned(),
    }
}

/// Where the filament is on its path: to a tenth of a millimetre while it fits, metres once printing adds up
/// (`412.6 mm`, `4821 mm`, `48.21 m`).
pub fn path_distance(millimetres: f64) -> String {
    quantity(millimetres, LENGTH, Fit::width(4, 0.1))
}

/// A length that is typed in whole millimetres (`470 mm`).
pub fn whole_length(millimetres: f64) -> String {
    format!("{} mm", fixed(millimetres, 0))
}

/// Heights of the print: each layer step shows (`0.28 mm`), above 100 mm one decimal is left (`245.0 mm`).
const HEIGHT: Fit = Fit::width(4, 0.01);

pub fn height(millimetres: f64) -> String {
    quantity(millimetres, LENGTH, HEIGHT)
}

/// Current of object height, e.g. `0.20 / 245.0 mm`.
pub fn height_of(current_millimetres: f64, object_millimetres: f64) -> String {
    quantity_pair(current_millimetres, object_millimetres, LENGTH, HEIGHT)
}

/// What the encoder leaves of the length it watches, e.g. `7.5 / 12.0 mm`.
pub fn encoder_headroom(headroom_millimetres: f64, detection_millimetres: f64) -> String {
    quantity_pair(headroom_millimetres, detection_millimetres, LENGTH, Fit::width(3, 0.1))
}

/// An axis position to the hundredth, as Klipper takes it: `152.30 mm`.
pub fn axis_position(millimetres: f64) -> String {
    quantity(millimetres, LENGTH, Fit::width(5, 0.01))
}

/// The range an axis takes, e.g. `0.0–301.0 mm`.
pub fn axis_range(low_millimetres: f64, high_millimetres: f64) -> String {
    format!("{}–{} mm", fixed(low_millimetres, 1), fixed(high_millimetres, 1))
}

/// The heights a probe's table covers, to the hundredth like layer heights: `0.05–7.10 mm`.
pub fn height_span(low_millimetres: f64, high_millimetres: f64) -> String {
    format!("{}–{} mm", fixed(low_millimetres, 2), fixed(high_millimetres, 2))
}

/// A height or deviation the probe measured, to a tenth of a micrometre: probes repeat within a few hundredths of
/// a millimetre, `0.0125 mm`.
pub fn probe_height(millimetres: f64) -> String {
    format!("{} mm", fixed(millimetres, 4))
}

/// Deviation of a bed mesh to the micrometre, e.g. `0.123 mm`.
pub fn mesh_deviation(millimetres: f64) -> String {
    quantity(millimetres, LENGTH, Fit::width(4, 0.001))
}

/// A nozzle diameter as given (`0.4 mm`, `0.25 mm`).
pub fn nozzle_diameter(millimetres: f64) -> String {
    format!("{millimetres} mm")
}

/// A resonance frequency to the tenth, as Klipper reports it: `53.8 Hz`.
pub fn frequency(hertz: f64) -> String {
    format!("{} Hz", fixed(hertz, 1))
}

/// An acceleration in whole units, as Klipper suggests it: `8400 mm/s²`.
pub fn acceleration(millimetres_per_second_squared: f64) -> String {
    format!("{} mm/s²", fixed(millimetres_per_second_squared, 0))
}

// Temperatures follow `units.slint` of the UI, which formats the live values itself.

/// `215 °C`, or to tenths for a measured value (`214.8 °C`).
pub fn temperature(celsius: f64, decimals: usize) -> String {
    format!("{celsius:.decimals$} °C")
}

/// Measured and target temperature in one unit, the target in whole degrees: `210.3 / 215 °C`.
pub fn temperature_of(celsius: f64, target_celsius: f64) -> String {
    format!("{celsius:.1} / {target_celsius:.0} °C")
}

/// A range in whole degrees: `180–300 °C`.
pub fn temperature_range(low_celsius: f64, high_celsius: f64) -> String {
    format!("{low_celsius:.0}–{high_celsius:.0} °C")
}

/// Compact whole degrees where the context says Celsius (file facts, hints): `215°`.
pub fn degrees(celsius: f64) -> String {
    format!("{celsius:.0}°")
}

/// A temperature of the status bar in whole degrees: the reading, with the target while it is outside the control
/// window (`150° / 215°`).
pub fn bar_temperature(reading: &BarReading) -> String {
    match reading.target {
        Some(target) => format!("{} / {}", degrees(reading.temperature), degrees(target)),
        None => degrees(reading.temperature),
    }
}

pub fn clock(time: DateTime<Local>) -> String {
    time.format("%H:%M").to_string()
}

/// Time of day at which a remaining duration ends; with date if it is no longer today.
pub fn finish_time(now: DateTime<Local>, remaining_seconds: f64) -> String {
    moment(now, now + chrono::Duration::seconds(remaining_seconds.max(0.0).round() as i64))
}

/// Time of day of a moment given in Unix seconds; with date if it is not today.
pub fn unix_moment(now: DateTime<Local>, unix_seconds: f64) -> String {
    local_time(unix_seconds).map_or_else(String::new, |time| moment(now, time))
}

/// A moment in Unix seconds as the short time beside a result: `12:43` today, else its day `05.12.`.
pub fn short_moment<Tz: TimeZone>(now: &DateTime<Tz>, unix_seconds: i64) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let Some(time) = DateTime::from_timestamp(unix_seconds, 0).map(|time| time.with_timezone(&now.timezone())) else {
        return String::new();
    };
    if time.date_naive() == now.date_naive() {
        time.format("%H:%M").to_string()
    } else {
        time.format("%d.%m.").to_string()
    }
}

fn moment(now: DateTime<Local>, time: DateTime<Local>) -> String {
    if time.date_naive() == now.date_naive() { clock(time) } else { time.format("%d.%m. %H:%M").to_string() }
}

pub fn unix_clock(unix_seconds: f64) -> String {
    local_time(unix_seconds).map_or_else(String::new, |time| time.format("%H:%M:%S").to_string())
}

pub fn unix_date(unix_seconds: f64) -> String {
    local_time(unix_seconds).map_or_else(String::new, |time| time.format("%d.%m.%Y %H:%M").to_string())
}

/// The date on a recent file: day and time, of another year the day with its year. Never the time alone: the page can
/// stand for days.
pub fn unix_short_date(now: DateTime<Local>, unix_seconds: f64) -> String {
    local_time(unix_seconds).map_or_else(String::new, |time| {
        let pattern = if time.year() == now.year() { "%d.%m. %H:%M" } else { "%d.%m.%Y" };
        time.format(pattern).to_string()
    })
}

fn local_time(unix_seconds: f64) -> Option<DateTime<Local>> {
    Local.timestamp_opt(unix_seconds as i64, 0).single()
}

/// Display name of a G-code file: without folder and extension.
pub fn job_name(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    let lower = file.to_ascii_lowercase();
    [".gcode", ".gco", ".g"]
        .iter()
        .find(|extension| lower.ends_with(*extension))
        .map_or(file, |extension| &file[..file.len() - extension.len()])
        .to_owned()
}

/// Display name of a service or update-manager entry (`klipper` → `Klipper`): first letter upper case, the rest as is.
pub fn service_name(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// A certificate fingerprint (`AB:CD:…`, 32 pairs) as lines of 8 pairs, so all of it is readable on a small display.
pub fn fingerprint_lines(fingerprint: &str) -> String {
    let pairs: Vec<&str> = fingerprint.split(':').collect();
    pairs.chunks(8).map(|line| line.join(":")).collect::<Vec<_>>().join("\n")
}

/// A certificate fingerprint as its first and last four pairs, to recognise it (`3F:A1:9C:07 … 5E:22:B0:4D`).
pub fn fingerprint_short(fingerprint: &str) -> String {
    let pairs: Vec<&str> = fingerprint.split(':').collect();
    if pairs.len() <= 8 {
        return fingerprint.to_owned();
    }
    format!("{} … {}", pairs[..4].join(":"), pairs[pairs.len() - 4..].join(":"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_fingerprint() -> String {
        (0..32).map(|index| format!("{:02X}", index * 7 + 3)).collect::<Vec<_>>().join(":")
    }

    #[test]
    fn klippers_hyphens_become_signs_and_dashes_only_in_numbers() {
        assert_eq!(typographic("-0.050"), "−0.050");
        assert_eq!(typographic("0.050-7.100"), "0.050–7.100");
        for text in ["0.050", "mzv", "pei-textured", "-", "0.01, 0, -0.01"] {
            assert_eq!(typographic(text), text);
        }
    }

    #[test]
    fn a_fingerprint_is_split_into_four_lines_of_eight_pairs() {
        let lines = fingerprint_lines(&sample_fingerprint());

        assert_eq!(lines.lines().count(), 4);
        assert!(lines.lines().all(|line| line.split(':').count() == 8));
        assert_eq!(lines.replace('\n', ":"), sample_fingerprint());
        assert_eq!(lines.lines().next(), Some("03:0A:11:18:1F:26:2D:34"));
    }

    #[test]
    fn the_bar_shows_a_target_only_when_the_core_hands_one() {
        let reading = |temperature, target| BarReading { temperature, target, regulating: true };
        assert_eq!(bar_temperature(&reading(214.6, None)), "215°");
        assert_eq!(bar_temperature(&reading(150.2, Some(215.0))), "150° / 215°");
    }

    #[test]
    fn a_short_fingerprint_keeps_the_first_and_last_four_pairs() {
        assert_eq!(fingerprint_short(&sample_fingerprint()), "03:0A:11:18 … C7:CE:D5:DC");
        assert_eq!(fingerprint_short("AB:CD"), "AB:CD");
    }

    #[test]
    fn a_probe_height_keeps_the_tenth_of_a_micrometre() {
        assert_eq!(probe_height(0.0062), "0.0062 mm");
        assert_eq!(probe_height(0.01177), "0.0118 mm");
    }

    #[test]
    fn a_table_span_keeps_the_hundredth() {
        assert_eq!(height_span(0.05, 7.1), "0.05–7.10 mm");
    }

    #[test]
    fn temperatures_share_one_unit() {
        assert_eq!(temperature(214.84, 1), "214.8 °C");
        assert_eq!(temperature(215.0, 0), "215 °C");
        assert_eq!(temperature_of(210.34, 215.0), "210.3 / 215 °C");
        assert_eq!(temperature_range(0.0, 300.0), "0–300 °C");
        assert_eq!(degrees(59.6), "60°");
    }

    #[test]
    fn durations_to_the_second_or_minute() {
        assert_eq!(duration(725.0), "12 m 05 s");
        assert_eq!(duration_minutes(1_800.0), "30 m");
    }

    #[test]
    fn finish_time_adds_date_only_on_other_days() {
        let now = Local.with_ymd_and_hms(2026, 10, 21, 10, 0, 0).unwrap();

        assert_eq!(finish_time(now, 5_400.0), "11:30");
        assert_eq!(finish_time(now, 20.0 * 3600.0), "22.10. 06:00");
    }

    #[test]
    fn a_past_moment_carries_its_date_unless_it_is_today() {
        let now = Local.with_ymd_and_hms(2026, 10, 21, 10, 0, 0).unwrap();
        let earlier_today = Local.with_ymd_and_hms(2026, 10, 21, 8, 15, 0).unwrap().timestamp() as f64;
        let yesterday = Local.with_ymd_and_hms(2026, 10, 20, 23, 5, 0).unwrap().timestamp() as f64;

        assert_eq!(unix_moment(now, earlier_today), "08:15");
        assert_eq!(unix_moment(now, yesterday), "20.10. 23:05");
    }

    #[test]
    fn a_recent_file_shows_its_day_always_and_the_time_only_within_the_year() {
        let now = Local.with_ymd_and_hms(2026, 12, 28, 13, 0, 0).unwrap();
        let at = |year, month, day, hour, minute| {
            let time = Local.with_ymd_and_hms(year, month, day, hour, minute, 0).unwrap();
            unix_short_date(now, time.timestamp() as f64)
        };

        assert_eq!(at(2026, 12, 28, 11, 52), "28.12. 11:52");
        assert_eq!(at(2026, 1, 3, 8, 5), "03.01. 08:05");
        assert_eq!(at(2025, 11, 24, 12, 41), "24.11.2025");
    }

    #[test]
    fn service_names_start_with_a_capital() {
        assert_eq!(service_name("klipper"), "Klipper");
        assert_eq!(service_name("crowsnest"), "Crowsnest");
        assert_eq!(service_name("KlipperScreen"), "KlipperScreen");
        assert_eq!(service_name(""), "");
    }

    #[test]
    fn lengths_weights_and_names() {
        assert_eq!(filament_length(1234.0), "1.2 m");
        assert_eq!(filament_weight_of(54.0, 613.0), "54 / 613 g");
        assert_eq!(filament_weight(4.56), "4.6 g");
        assert_eq!(filament_weight(23.4), "23 g");
        assert_eq!(path_distance(48_213.7), "48.21 m");
        assert_eq!(height_of(0.2, 245.0), "0.20 / 245.0 mm");
        assert_eq!(encoder_headroom(7.5, 12.0), "7.5 / 12.0 mm");
        assert_eq!(mesh_deviation(0.1234), "0.123 mm");
        assert_eq!(nozzle_diameter(0.25), "0.25 mm");
        assert_eq!(job_name("parts/Voron Cube.gcode"), "Voron Cube");
        assert_eq!(job_name("plain"), "plain");
    }
}
