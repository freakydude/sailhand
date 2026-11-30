//! Heaters with a target (`extruder`, `heater_bed`, `heater_generic`, `temperature_fan`, additional extruders) and
//! temperatures without one (Klipper's list of sensors and drivers that measure their own).

use super::devices;
use super::setup::is_additional_extruder;
use super::status::label;
use crate::sources::fields::{number, section};
use crate::sources::objects::ObjectStore;
use serde_json::Value;

/// The Klipper object of the nozzle heater.
pub const NOZZLE_HEATER: &str = "extruder";
/// The Klipper object of the bed heater.
pub const BED_HEATER: &str = "heater_bed";

/// Heater with a target temperature; `object` is the Klipper object name, e.g. `heater_generic chamber`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Heater {
    pub object: String,
    pub label: String,
    pub temperature: f64,
    pub target: f64,
    pub power: f64,
    /// `min_temp`/`max_temp` from the Klipper configuration; Klipper rejects targets outside (except 0 = off).
    pub min_temp: f64,
    pub max_temp: Option<f64>,
    /// Klipper's `verify_heater` tolerance around the target ([`DEFAULT_HYSTERESIS`] unless configured).
    pub hysteresis: f64,
    /// A nozzle extrudes only above this (`min_extrude_temp`, Klipper's default 170); `None` for other heaters.
    pub min_extrude_temp: Option<f64>,
    /// The nozzle's `nozzle_diameter` in mm from the configuration; `None` for other heaters.
    pub nozzle_diameter: Option<f64>,
    /// Only cools (`temperature_fan`): staying below the target is no deviation.
    pub cools_only: bool,
    /// Moonraker keeps a temperature history of it; see [`history_objects`].
    pub has_history: bool,
    /// The PID values in printer.cfg (`configfile.settings`, lower case `pid_kp`, ...); only with `control: pid`.
    pub pid: Option<PidValues>,
}

/// `pid_Kp`, `pid_Ki` and `pid_Kd` of a heater.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PidValues {
    pub kp: f64,
    pub ki: f64,
    pub kd: f64,
}

impl PidValues {
    /// `value_of` gives a value by its short name (`"kp"`); `None` unless all three exist.
    pub fn read(value_of: impl Fn(&str) -> Option<f64>) -> Option<Self> {
        Some(Self { kp: value_of("kp")?, ki: value_of("ki")?, kd: value_of("kd")? })
    }
}

/// From here a `max_temp` is Klipper's placeholder for "none" (`temperature_sensor` defaults to 99999999.9).
const UNSET_MAX_TEMP: f64 = 1_000_000.0;
/// Klipper's default of `verify_heater` `hysteresis` (°C).
pub const DEFAULT_HYSTERESIS: f64 = 5.0;
/// Klipper's default of the extruder's `min_extrude_temp` (°C).
pub const DEFAULT_MIN_EXTRUDE_TEMP: f64 = 170.0;

impl Heater {
    /// The heater of a nozzle: Klipper's `extruder`, or `extruder1`, `extruder2`, … of a printer with several.
    pub fn is_nozzle(&self) -> bool {
        self.object == NOZZLE_HEATER || is_additional_extruder(&self.object)
    }

    /// Target after pressing + or − (`step` with sign): jumps over the forbidden range between off and
    /// `min_temp` and stops at `max_temp`.
    pub fn stepped_target(&self, step: f64) -> f64 {
        let maximum = self.max_temp.unwrap_or(f64::INFINITY);
        let next = (self.target + step).min(maximum);
        if next <= 0.0 || (step < 0.0 && next < self.min_temp) { 0.0 } else { next.max(self.min_temp) }
    }

    pub fn can_raise(&self) -> bool {
        self.max_temp.is_none_or(|maximum| self.target < maximum)
    }

    /// Klipper takes 0 (off) or a target between `min_temp` and `max_temp`.
    pub fn accepts_target(&self, target: f64) -> bool {
        target == 0.0 || (target >= self.min_temp && self.max_temp.is_none_or(|maximum| target <= maximum))
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TemperatureSensor {
    pub object: String,
    pub label: String,
    /// `None` if the sensor has no value right now, e.g. a stepper driver that is switched off.
    pub temperature: Option<f64>,
    /// `min_temp`/`max_temp` from the configuration, where it has them; Klipper shuts down outside. For a stepper
    /// driver the operating range of its datasheet (see [`DRIVER_RANGE`]).
    pub min_temp: Option<f64>,
    pub max_temp: Option<f64>,
    /// Lowest and highest reading since Klipper started (`measured_min_temp`/`measured_max_temp`); none before the
    /// first reading and for sensors without them.
    pub measured: Option<(f64, f64)>,
    /// Moonraker keeps a temperature history of it; see [`history_objects`].
    pub has_history: bool,
}

/// The objects in Moonraker's temperature store (`server.temperature_store` without monitors): Moonraker builds it
/// from Klipper's `heaters.available_sensors`, which therefore tells it as soon as Klipper is ready. The store itself
/// answers `{}` until Moonraker has set it up a moment later. Stepper drivers are only `available_monitors`.
fn history_objects(store: &ObjectStore) -> Vec<&str> {
    store
        .object("heaters")
        .and_then(|heaters| heaters.get("available_sensors"))
        .and_then(Value::as_array)
        .map(|names| names.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// Extruder first, then bed, then additional heaters in object order.
pub(super) fn read_heaters(store: &ObjectStore) -> Vec<Heater> {
    let settings = store.object("configfile").and_then(|configfile| configfile.get("settings"));
    let with_history = history_objects(store);
    let heater = |name: &str, value: &Value| {
        let section = |name: &str| settings.and_then(|settings| section(settings, "", name));
        let verify = section(&format!("verify_heater {}", name.rsplit(' ').next().unwrap_or(name)));
        heater(name, value, section(name), verify, with_history.contains(&name))
    };
    let mut heaters: Vec<Heater> = [NOZZLE_HEATER, BED_HEATER]
        .into_iter()
        .filter_map(|name| store.object(name).map(|value| heater(name, value)))
        .collect();
    let extra = store.object("heaters").map(listed_extra_heaters).unwrap_or_default();
    heaters.extend(extra.into_iter().filter_map(|name| store.object(name).map(|value| heater(name, value))));
    heaters
}

/// A `temperature_fan` has a target like a heater, but Klipper lists it only as a sensor (`temperature_fan.py`
/// registers no heater).
const TEMPERATURE_FAN: &str = "temperature_fan ";

/// The heaters besides the nozzle and the bed from Klipper's own lists in `heaters` (`klippy/extras/heaters.py`,
/// master 2026-11-30), in its order: `available_heaters` holds every heater a module sets up (`heater_generic`,
/// additional extruders, plugins); then the `temperature_fan`s from `available_sensors`. Helpers (`_name`) stay hidden.
pub(super) fn listed_extra_heaters(heaters: &Value) -> Vec<&str> {
    let heater_names =
        listed(heaters, "available_heaters").into_iter().filter(|name| ![NOZZLE_HEATER, BED_HEATER].contains(name));
    let temperature_fans =
        listed(heaters, "available_sensors").into_iter().filter(|name| name.starts_with(TEMPERATURE_FAN));
    heater_names.chain(temperature_fans).filter(|name| !devices::is_hidden(name)).collect()
}

/// One of Klipper's name lists in `heaters`; empty when Klipper has none.
fn listed<'a>(heaters: &'a Value, key: &str) -> Vec<&'a str> {
    heaters.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect()
}

fn heater(
    object: &str,
    value: &Value,
    settings: Option<&Value>,
    verify_heater: Option<&Value>,
    has_history: bool,
) -> Heater {
    let settings = settings.unwrap_or(&Value::Null);
    let is_nozzle = object == NOZZLE_HEATER || is_additional_extruder(object);
    Heater {
        object: object.to_owned(),
        label: label(object),
        temperature: number(value, "temperature"),
        target: number(value, "target"),
        power: number(value, "power"),
        min_temp: number(settings, "min_temp").max(0.0),
        max_temp: settings.get("max_temp").and_then(Value::as_f64),
        hysteresis: verify_heater
            .and_then(|section| section.get("hysteresis"))
            .and_then(Value::as_f64)
            .unwrap_or(DEFAULT_HYSTERESIS),
        min_extrude_temp: is_nozzle
            .then(|| settings.get("min_extrude_temp").and_then(Value::as_f64).unwrap_or(DEFAULT_MIN_EXTRUDE_TEMP)),
        nozzle_diameter: is_nozzle.then(|| settings.get("nozzle_diameter").and_then(Value::as_f64)).flatten(),
        cools_only: object.starts_with(TEMPERATURE_FAN),
        has_history,
        pid: read_pid(settings),
    }
}

/// The values of a heater with `control: pid`; `settings` holds them as numbers under lower-case keys.
fn read_pid(settings: &Value) -> Option<PidValues> {
    let controlled = settings.get("control").and_then(Value::as_str) == Some("pid");
    controlled.then(|| PidValues::read(|name| settings.get(format!("pid_{name}")).and_then(Value::as_f64))).flatten()
}

/// A temperature without a target as Klipper lists it in `heaters`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ListedSensor<'a> {
    pub name: &'a str,
    /// A stepper driver that measures its own temperature (`available_monitors`).
    pub monitor: bool,
}

/// Klipper's own lists in `heaters` (`klippy/extras/heaters.py`, master 2026-11-30), in its order: every module that
/// registers a sensor (`available_sensors`: `temperature_sensor`, `temperature_probe`, `z_thermal_adjust`, ...) except
/// the heaters (`available_heaters`) and `temperature_fan`, both shown as heaters; then the stepper drivers with a
/// temperature register (`available_monitors`: `tmc2240`, `tmc5262`). Klipper lists the section, not the
/// `temperature_host`/`temperature_combined`/`bme280` object it adds beside it for the sensor type, so nothing shows
/// twice. Helpers (`_name`) stay hidden.
pub(super) fn listed_sensors(heaters: &Value) -> Vec<ListedSensor<'_>> {
    let heater_names = listed(heaters, "available_heaters");
    let sensors = listed(heaters, "available_sensors")
        .into_iter()
        .filter(|name| !heater_names.contains(name) && !name.starts_with(TEMPERATURE_FAN))
        .map(|name| ListedSensor { name, monitor: false });
    let monitors = listed(heaters, "available_monitors").into_iter().map(|name| ListedSensor { name, monitor: true });
    sensors.chain(monitors).filter(|sensor| !devices::is_hidden(sensor.name)).collect()
}

/// Range of the stepper drivers among the sensors, which have no `min_temp`/`max_temp`: the operating temperature
/// range of their datasheets (TMC2240 19-101548 Rev 2 11/23, TMC5262 19-102041 Rev 0 09/25: -40 to 125 °C). They shut
/// down at 165 °C (typical) at the power stages, but measure in the middle of the die; the TMC5262 sheet puts that
/// 20 to 40 °C cooler ("Thermal Protection and Shutdown"), so from 125 °C on the reading a shutdown can come.
const DRIVER_RANGE: (f64, f64) = (-40.0, 125.0);

/// `z_thermal_adjust` starts `measured_min_temp` and `measured_max_temp` at 0 and only widens them
/// (`z_thermal_adjust.py` l.44, l.147), so above freezing its minimum stays 0: not a measurement.
const WITHOUT_MEASURED_MINIMUM: &str = "z_thermal_adjust";

/// In the order of [`listed_sensors`].
pub(super) fn read_sensors(store: &ObjectStore) -> Vec<TemperatureSensor> {
    let with_history = history_objects(store);
    let settings = store.object("configfile").and_then(|configfile| configfile.get("settings"));
    let setting = |name: &str, key: &str| {
        settings
            .and_then(|settings| section(settings, "", name))
            .and_then(|section| section.get(key))
            .and_then(Value::as_f64)
    };
    // Klipper fills a missing `max_temp` of a sensor with 99999999.9: that is no limit.
    let maximum = |name: &str| setting(name, "max_temp").filter(|maximum| *maximum < UNSET_MAX_TEMP);
    let Some(heaters) = store.object("heaters") else {
        return Vec::new();
    };
    listed_sensors(heaters)
        .into_iter()
        .filter_map(|ListedSensor { name, monitor }| {
            let datasheet = monitor.then_some(DRIVER_RANGE);
            store.object(name).map(|value| TemperatureSensor {
                min_temp: setting(name, "min_temp").or(datasheet.map(|range| range.0)),
                max_temp: maximum(name).or(datasheet.map(|range| range.1)),
                object: name.to_owned(),
                label: label(name),
                temperature: value.get("temperature").and_then(Value::as_f64),
                measured: (name != WITHOUT_MEASURED_MINIMUM).then(|| measured_range(value)).flatten(),
                has_history: with_history.contains(&name),
            })
        })
        .collect()
}

/// Klipper starts `measured_min_temp` at 99999999 and `measured_max_temp` at 0 (`extras/temperature_sensor.py`), so
/// until the first reading the minimum lies above the maximum.
fn measured_range(value: &Value) -> Option<(f64, f64)> {
    let lowest = value.get("measured_min_temp").and_then(Value::as_f64)?;
    let highest = value.get("measured_max_temp").and_then(Value::as_f64)?;
    (lowest <= highest).then_some((lowest, highest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_of_an_object_with_capitals_are_found_in_lower_case() {
        let mut store = ObjectStore::default();
        store.replace(&json!({
            "temperature_sensor M8P": { "temperature": 40.0 },
            "heater_generic Dryer": { "temperature": 30.0, "target": 0.0, "power": 0.0 },
            "heaters": {
                "available_heaters": ["heater_generic Dryer"],
                "available_sensors": ["temperature_sensor M8P", "heater_generic Dryer"],
            },
            "configfile": { "settings": {
                "temperature_sensor m8p": { "min_temp": 10.0, "max_temp": 80.0 },
                "heater_generic dryer": { "min_temp": 0.0, "max_temp": 70.0 },
                "verify_heater dryer": { "hysteresis": 3.0 },
            } }
        }));
        assert_eq!(read_sensors(&store)[0].max_temp, Some(80.0));
        let dryer = &read_heaters(&store)[0];
        assert_eq!((dryer.max_temp, dryer.hysteresis), (Some(70.0), 3.0));
    }

    #[test]
    fn the_thermistor_of_a_probe_reads_like_a_temperature_sensor() {
        let mut store = ObjectStore::default();
        // As Frank's Voron reports it, with Klipper's defaults for the limits (2026-11-30).
        store.replace(&json!({
            "temperature_probe EDDY": {
                "temperature": 74.2, "measured_min_temp": 74.2, "measured_max_temp": 76.93,
                "in_calibration": false, "estimated_expansion": 0, "compensation_enabled": true,
            },
            "heaters": { "available_heaters": [], "available_sensors": ["temperature_probe EDDY"] },
            "configfile": { "settings": {
                "temperature_probe eddy": { "min_temp": -273.15, "max_temp": 99999999.9 },
            } }
        }));
        let probe = &read_sensors(&store)[0];
        assert_eq!(probe.object, "temperature_probe EDDY");
        assert_eq!((probe.temperature, probe.measured), (Some(74.2), Some((74.2, 76.93))));
        assert_eq!(probe.max_temp, None);
    }

    #[test]
    fn the_pid_values_of_printer_cfg_are_read_only_for_a_pid_heater() {
        let mut store = ObjectStore::default();
        store.replace(&json!({
            "extruder": { "temperature": 30.0, "target": 0.0, "power": 0.0 },
            "heater_bed": { "temperature": 30.0, "target": 0.0, "power": 0.0 },
            "configfile": { "settings": {
                // Klipper lists the settings under lower-case keys.
                "extruder": { "control": "pid", "pid_kp": 21.527, "pid_ki": 1.063, "pid_kd": 108.982 },
                "heater_bed": { "control": "watermark" },
            } }
        }));
        let heaters = read_heaters(&store);
        assert_eq!(heaters[0].pid, Some(PidValues { kp: 21.527, ki: 1.063, kd: 108.982 }));
        assert_eq!(heaters[1].pid, None);
    }

    #[test]
    fn the_measured_range_counts_from_the_first_reading() {
        let mut store = ObjectStore::default();
        store.replace(&json!({
            // Values of a Voron (2026-11-15); a fresh sensor still has Klipper's start values.
            "temperature_sensor EBB": { "temperature": 87.41, "measured_min_temp": 60.51, "measured_max_temp": 87.66 },
            "temperature_sensor fresh": { "temperature": 0.0, "measured_min_temp": 99999999.0, "measured_max_temp": 0.0 },
            // Klipper's start values of z_thermal_adjust are 0 and 0: the minimum stays there.
            "z_thermal_adjust": { "temperature": 31.0, "measured_min_temp": 0.0, "measured_max_temp": 35.2 },
            "heaters": {
                "available_sensors": ["temperature_sensor EBB", "temperature_sensor fresh", "z_thermal_adjust"],
            },
        }));
        let measured: Vec<_> = read_sensors(&store).iter().map(|sensor| sensor.measured).collect();
        assert_eq!(measured, [Some((60.51, 87.66)), None, None]);
    }

    #[test]
    fn a_sensor_with_klippers_placeholder_maximum_has_no_limit() {
        let mut store = ObjectStore::default();
        store.replace(&json!({
            "temperature_sensor chamber": { "temperature": 30.0 },
            "temperature_sensor mcu": { "temperature": 40.0 },
            "heaters": { "available_sensors": ["temperature_sensor chamber", "temperature_sensor mcu"] },
            "configfile": { "settings": {
                "temperature_sensor chamber": { "min_temp": 10.0, "max_temp": 99999999.9 },
                "temperature_sensor mcu": { "min_temp": 10.0, "max_temp": 80.0 },
            } }
        }));
        let sensors = read_sensors(&store);
        let limits: Vec<_> = sensors.iter().map(|sensor| (sensor.object.as_str(), sensor.max_temp)).collect();
        assert_eq!(limits, [("temperature_sensor chamber", None), ("temperature_sensor mcu", Some(80.0))]);
    }

    #[test]
    fn stepper_drivers_take_the_operating_range_of_their_datasheet() {
        let mut store = ObjectStore::default();
        store.replace(&json!({
            "tmc2240 stepper_x": { "temperature": 45.0 },
            "tmc5262 stepper_y": { "temperature": null },
            "heaters": { "available_monitors": ["tmc2240 stepper_x", "tmc5262 stepper_y"] },
        }));
        let ranges: Vec<_> = read_sensors(&store).iter().map(|sensor| (sensor.min_temp, sensor.max_temp)).collect();
        assert_eq!(ranges, [(Some(-40.0), Some(125.0)); 2]);
    }

    #[test]
    fn every_extruder_heats_a_nozzle() {
        let heater = |object: &str| Heater { object: object.into(), ..Heater::default() };

        assert!(heater("extruder").is_nozzle() && heater("extruder2").is_nozzle());
        assert!(!heater("heater_bed").is_nozzle() && !heater("heater_generic extruder_box").is_nozzle());
    }
    use crate::sources::PrinterStatus;
    use serde_json::json;

    #[test]
    fn reads_heater_limits_from_the_configuration() {
        let mut store = ObjectStore::default();
        store.replace(&json!({
            "extruder": { "temperature": 20.0, "target": 0.0 },
            "heater_bed": { "temperature": 20.0, "target": 0.0 },
            "configfile": { "settings": { "extruder": { "min_temp": 10.0, "max_temp": 280.0 } } }
        }));
        let status = PrinterStatus::from_store(&store);

        let nozzle = status.heater("extruder").unwrap();
        assert_eq!((nozzle.min_temp, nozzle.max_temp), (10.0, Some(280.0)));
        let bed = status.heater("heater_bed").unwrap();
        assert_eq!((bed.min_temp, bed.max_temp), (0.0, None));
    }

    #[test]
    fn only_klippers_available_sensors_have_a_history() {
        let mut store = ObjectStore::default();
        store.replace(&json!({
            "extruder": { "temperature": 20.0, "target": 0.0 },
            "heater_bed": { "temperature": 20.0, "target": 0.0 },
            "temperature_sensor mcu": { "temperature": 40.0 },
            "tmc2240 stepper_x": { "temperature": 30.0 },
            "heaters": {
                "available_heaters": ["extruder", "heater_bed"],
                "available_sensors": ["extruder", "heater_bed", "temperature_sensor mcu"],
                "available_monitors": ["tmc2240 stepper_x"]
            }
        }));
        let status = PrinterStatus::from_store(&store);

        assert!(status.heaters.iter().all(|heater| heater.has_history));
        let sensors: Vec<(&str, bool)> =
            status.sensors.iter().map(|sensor| (sensor.object.as_str(), sensor.has_history)).collect();
        assert_eq!(sensors, [("temperature_sensor mcu", true), ("tmc2240 stepper_x", false)]);
    }

    #[test]
    fn targets_are_accepted_off_or_between_the_limits() {
        let nozzle = Heater { min_temp: 10.0, max_temp: Some(280.0), ..Heater::default() };
        let accepted: Vec<bool> = [0.0, 5.0, 10.0, 280.0, 281.0].map(|target| nozzle.accepts_target(target)).into();
        assert_eq!(accepted, [true, false, true, true, false]);

        let without_maximum = Heater { min_temp: 0.0, max_temp: None, ..Heater::default() };
        assert!(without_maximum.accepts_target(500.0));
    }

    #[test]
    fn steps_skip_the_range_below_min_temp_and_stop_at_max_temp() {
        let heater = |target| Heater { target, min_temp: 40.0, max_temp: Some(280.0), ..Heater::default() };

        assert_eq!(heater(0.0).stepped_target(5.0), 40.0);
        assert_eq!(heater(40.0).stepped_target(5.0), 45.0);
        assert_eq!(heater(45.0).stepped_target(-10.0), 0.0);
        assert_eq!(heater(60.0).stepped_target(-10.0), 50.0);
        assert_eq!(heater(0.0).stepped_target(-5.0), 0.0);
        assert_eq!(heater(275.0).stepped_target(10.0), 280.0);
        assert_eq!(heater(300.0).stepped_target(-5.0), 280.0);
        assert!(!heater(280.0).can_raise());

        let unlimited = Heater { target: 0.0, ..Heater::default() };
        assert_eq!(unlimited.stepped_target(5.0), 5.0);
        assert!(unlimited.can_raise());
    }
}
