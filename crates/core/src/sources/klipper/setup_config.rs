//! What the setup helpers read from the configuration (`configfile.settings`, section names in lower case): the
//! extruders, accelerometers, steppers, endstops, the probe and the load cells. Klipper lists a section there only
//! once one of its options was read (`klippy/configfile.py` l.29-47, l.447-449).

use super::commands::{ACCELEROMETER_QUERY, parameter_value};
use super::extruder::{DEFAULT_MAX_EXTRUDE_ONLY_MM, is_extruder_section};
use serde_json::{Map, Value};

/// An extruder with its own stepper: only that one has `SET_EXTRUDER_ROTATION_DISTANCE`
/// (`klippy/kinematics/extruder.py` l.12, l.35-37, l.178-181).
#[derive(Debug, Clone, PartialEq)]
pub struct ExtruderConfig {
    /// The section name, which is the `EXTRUDER=` of its commands (the last word of the section).
    pub name: String,
    /// `rotation_distance` in mm per turn as configured.
    pub rotation_distance: f64,
    /// `max_extrude_only_distance` in mm: Klipper refuses longer moves of the extruder alone
    /// (`extruder.py` l.168-169, l.215-221).
    pub max_extrude_only_mm: f64,
}

/// The extruders with a stepper, in the order of their names.
pub(super) fn extruders(settings: Option<&Value>) -> Vec<ExtruderConfig> {
    let Some(sections) = sections(settings) else { return Vec::new() };
    sections
        .iter()
        .filter(|(name, _)| is_extruder_section(name))
        .filter_map(|(name, options)| {
            Some(ExtruderConfig {
                name: name.clone(),
                rotation_distance: options.get("rotation_distance")?.as_f64()?,
                max_extrude_only_mm: options
                    .get("max_extrude_only_distance")
                    .and_then(Value::as_f64)
                    .unwrap_or(DEFAULT_MAX_EXTRUDE_ONLY_MM),
            })
        })
        .collect()
}

/// `[resonance_tester]`: only then Klipper registers `SHAPER_CALIBRATE` and `MEASURE_AXES_NOISE`
/// (`klippy/extras/resonance_tester.py` l.288-297).
pub(super) fn resonance_tester(settings: Option<&Value>) -> bool {
    sections(settings).is_some_and(|sections| sections.contains_key("resonance_tester"))
}

/// The accelerometers Klipper supports (`docs/Config_Reference.md` l.1815-1965).
const ACCELEROMETERS: [&str; 6] = ["adxl345", "lis2dw", "lis3dh", "mpu9250", "icm20948", "bmi160"];

/// The accelerometer sections, such as `adxl345` or `lis2dw toolhead`; each has `ACCELEROMETER_QUERY` with or without
/// `[resonance_tester]` (`klippy/extras/adxl345.py` l.110-139).
pub(super) fn accelerometers(settings: Option<&Value>) -> Vec<String> {
    let Some(sections) = sections(settings) else { return Vec::new() };
    sections.keys().filter(|name| ACCELEROMETERS.contains(&kind_of(name))).cloned().collect()
}

/// `ACCELEROMETER_QUERY` for an accelerometer section: `CHIP=` names a chip with a name; the unnamed one is queried
/// without it (`klippy/extras/adxl345.py` l.110-139).
pub fn accelerometer_query(section: &str) -> String {
    match section.split_once(' ') {
        Some((_, name)) => format!("{ACCELEROMETER_QUERY} CHIP={}", parameter_value(name.trim())),
        None => ACCELEROMETER_QUERY.to_owned(),
    }
}

/// The probe that is no Eddy probe; each registers itself as `probe`, so a printer has at most one
/// (`klippy/extras/probe.py` l.621, l.633-634, `bltouch.py` l.291-305, `smart_effector.py` l.168-182,
/// `load_cell_probe.py` l.693-708).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeKind {
    /// `[probe]`: a switch beside the nozzle.
    Probe,
    BlTouch,
    /// `[smart_effector]`: the nozzle itself presses the effector.
    SmartEffector,
    /// `[load_cell_probe]`: the nozzle taps a load cell; it answers no `QUERY_PROBE` (`load_cell_probe.py` l.693,
    /// `probe.py` l.77-78).
    LoadCell,
}

impl ProbeKind {
    /// Whether `QUERY_PROBE` reads the probe's pin: only a probe built with an endstop query (`probe.py` l.77-83).
    pub fn answers_query(self) -> bool {
        self != Self::LoadCell
    }

    /// Whether Klipper's guide measures its X/Y offset with a mark under it (`docs/Probe_Calibrate.md` l.3-5, l.9-44):
    /// a `[probe]` or `[bltouch]`; the smart effector and the load cell probe press with the nozzle itself.
    pub fn has_xy_offset(self) -> bool {
        matches!(self, Self::Probe | Self::BlTouch)
    }
}

/// The section of a probe in the configuration; each reads `x_offset` with a default, so it is always listed
/// (`probe.py` l.415).
pub(super) fn probe_kind(settings: Option<&Value>) -> Option<ProbeKind> {
    let sections = sections(settings)?;
    [
        ("bltouch", ProbeKind::BlTouch),
        ("smart_effector", ProbeKind::SmartEffector),
        ("load_cell_probe", ProbeKind::LoadCell),
        ("probe", ProbeKind::Probe),
    ]
    .into_iter()
    .find(|(section, _)| sections.contains_key(*section))
    .map(|(_, kind)| kind)
}

/// The prefix of the steppers of a rail (`stepper_x`, `stepper_z1`, `stepper_a`).
const RAIL_STEPPER_PREFIX: &str = "stepper_";
/// Happy Hare's steppers belong to the MMU (Block B), not to the hardware check (assumed naming `[stepper_mmu_*]`).
const MMU_STEPPER_PREFIX: &str = "stepper_mmu";
const EXTRUDER_STEPPER_PREFIX: &str = "extruder_stepper ";

/// Every stepper `STEPPER_BUZZ` takes, by its full section name: the rails' steppers (each has a `step_pin`,
/// `klippy/stepper.py` l.26, l.265-285), the extruders with a stepper (`kinematics/extruder.py` l.178-181) and each
/// `[extruder_stepper]` (`extras/extruder_stepper.py` l.9-12). Rails first, each kind in the order of its names.
pub(super) fn steppers(settings: Option<&Value>) -> Vec<String> {
    let Some(sections) = sections(settings) else { return Vec::new() };
    let is_rail = |name: &str, options: &Value| {
        name.starts_with(RAIL_STEPPER_PREFIX)
            && !name.starts_with(MMU_STEPPER_PREFIX)
            && options.get("step_pin").is_some()
    };
    let is_extruder =
        |name: &str, options: &Value| is_extruder_section(name) && options.get("rotation_distance").is_some();
    let rails = sections.iter().filter(|(name, options)| is_rail(name, options));
    let extruders = sections.iter().filter(|(name, options)| is_extruder(name, options));
    let extruder_steppers = sections.iter().filter(|(name, _)| name.starts_with(EXTRUDER_STEPPER_PREFIX));
    rails.chain(extruders).chain(extruder_steppers).map(|(name, _)| name.clone()).collect()
}

/// A rail with an `endstop_pin`: Klipper then has `QUERY_ENDSTOPS` (`klippy/stepper.py` l.336-339).
pub(super) fn has_endstops(settings: Option<&Value>) -> bool {
    sections(settings).is_some_and(|sections| {
        sections
            .iter()
            .any(|(name, options)| name.starts_with(RAIL_STEPPER_PREFIX) && options.get("endstop_pin").is_some())
    })
}

const LOAD_CELL: &str = "load_cell";
const LOAD_CELL_PROBE: &str = "load_cell_probe";

/// The load cells, `[load_cell]`, `[load_cell <name>]` and `[load_cell_probe]`, each listed by its `sensor_type`
/// (`klippy/extras/load_cell.py` l.533-544, `load_cell_probe.py` l.679).
pub(super) fn load_cells(settings: Option<&Value>) -> Vec<String> {
    let Some(sections) = sections(settings) else { return Vec::new() };
    sections.keys().filter(|name| kind_of(name) == LOAD_CELL || *name == LOAD_CELL_PROBE).cloned().collect()
}

/// The `LOAD_CELL=` of a load cell section: the last word of the section (`load_cell.py` l.63-67).
pub fn load_cell_name(section: &str) -> &str {
    section.split_whitespace().last().unwrap_or(section)
}

/// The section of `LOAD_CELL=<name>`: the reverse of [`load_cell_name`], which only `[load_cell load_cell]` would
/// make ambiguous.
pub fn load_cell_section(name: &str) -> String {
    if name == LOAD_CELL || name == LOAD_CELL_PROBE { name.to_owned() } else { format!("{LOAD_CELL} {name}") }
}

/// Whether `section` is the load cell probe, the one with `LOAD_CELL_TEST_TAP`.
pub fn is_load_cell_probe(section: &str) -> bool {
    section == LOAD_CELL_PROBE
}

/// Each of `names` (lower case, from `settings`) as the section is written in `config`; a name without a section
/// there stays.
pub(super) fn as_written(names: &mut [String], config: Option<&Value>) {
    let Some(written) = sections(config) else { return };
    for name in names {
        if let Some(section) = written.keys().find(|section| section.eq_ignore_ascii_case(name)) {
            name.clone_from(section);
        }
    }
}

fn sections(settings: Option<&Value>) -> Option<&Map<String, Value>> {
    settings.and_then(Value::as_object)
}

/// The kind of a section, the word before its name.
fn kind_of(section: &str) -> &str {
    section.split_once(' ').map_or(section, |(kind, _)| kind)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_extruders_with_a_stepper_are_read_with_klippers_default_limit() {
        let settings = json!({
            "extruder": { "rotation_distance": 22.6789, "max_extrude_only_distance": 150.0 },
            "extruder1": { "rotation_distance": 7.71 },
            "extruder_stepper belt": { "rotation_distance": 33.0 },
            "extruder2": { "shared_heater": "extruder" }
        });
        let extruders = extruders(Some(&settings));
        let names: Vec<&str> = extruders.iter().map(|extruder| extruder.name.as_str()).collect();
        assert_eq!(names, ["extruder", "extruder1"]);
        assert_eq!(extruders[0].max_extrude_only_mm, 150.0);
        assert_eq!(extruders[1].max_extrude_only_mm, 50.0);
    }

    #[test]
    fn accelerometers_are_read_without_the_tester_and_queried_by_their_name() {
        let settings = json!({ "adxl345": {}, "lis2dw toolhead": {}, "extruder": {} });
        assert_eq!(accelerometers(Some(&settings)), ["adxl345", "lis2dw toolhead"]);
        assert!(!resonance_tester(Some(&settings)));
        assert!(resonance_tester(Some(&json!({ "resonance_tester": {} }))));
        assert_eq!(accelerometer_query("adxl345"), "ACCELEROMETER_QUERY");
        assert_eq!(accelerometer_query("lis2dw toolhead"), "ACCELEROMETER_QUERY CHIP=toolhead");
    }

    #[test]
    fn steppers_are_the_rails_then_the_extruders_and_extruder_steppers() {
        let settings = json!({
            "stepper_x": { "step_pin": "PA1", "endstop_pin": "PA2" },
            "stepper_z1": { "step_pin": "PB1" },
            "stepper_z": { "step_pin": "PB2", "endstop_pin": "probe:z_virtual_endstop" },
            "stepper_mmu_gear": { "step_pin": "mmu:PA0" },
            "extruder": { "rotation_distance": 22.6 },
            "extruder1": { "shared_heater": "extruder" },
            "extruder_stepper belt": { "rotation_distance": 33.0 }
        });
        assert_eq!(
            steppers(Some(&settings)),
            ["stepper_x", "stepper_z", "stepper_z1", "extruder", "extruder_stepper belt"]
        );
        assert!(has_endstops(Some(&settings)));
        assert!(!has_endstops(Some(&json!({ "stepper_z1": { "step_pin": "PB1" } }))));
    }

    #[test]
    fn the_probe_kind_comes_from_its_section() {
        assert_eq!(probe_kind(Some(&json!({ "bltouch": { "x_offset": 0.0 } }))), Some(ProbeKind::BlTouch));
        assert_eq!(probe_kind(Some(&json!({ "load_cell_probe": { "x_offset": 0.0 } }))), Some(ProbeKind::LoadCell));
        assert_eq!(probe_kind(Some(&json!({ "probe": { "x_offset": 0.0 } }))), Some(ProbeKind::Probe));
        assert_eq!(probe_kind(Some(&json!({ "probe_eddy_current btt": {} }))), None);
        assert!(!ProbeKind::LoadCell.answers_query());
        assert!(ProbeKind::BlTouch.has_xy_offset() && !ProbeKind::SmartEffector.has_xy_offset());
    }

    #[test]
    fn load_cells_are_found_by_section_and_named_by_its_last_word() {
        let settings = json!({ "load_cell": {}, "load_cell scale": {}, "load_cell_probe": {}, "load_cells": {} });
        assert_eq!(load_cells(Some(&settings)), ["load_cell", "load_cell scale", "load_cell_probe"]);
        for section in ["load_cell", "load_cell scale", "load_cell_probe"] {
            assert_eq!(load_cell_section(load_cell_name(section)), section);
        }
        assert_eq!(load_cell_name("load_cell scale"), "scale");
        assert!(is_load_cell_probe("load_cell_probe") && !is_load_cell_probe("load_cell"));
    }
}
