//! What the setup helpers of the extruder and the resonances read from the configuration (`configfile.settings`,
//! section names in lower case).

use super::commands::ACCELEROMETER_QUERY;
use super::extruder::{DEFAULT_MAX_EXTRUDE_ONLY_MM, is_extruder_section};
use serde_json::Value;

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
    let Some(sections) = settings.and_then(Value::as_object) else { return Vec::new() };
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

/// `[resonance_tester]` with the accelerometers of the printer: only then Klipper registers `SHAPER_CALIBRATE` and
/// `MEASURE_AXES_NOISE` (`klippy/extras/resonance_tester.py` l.288-297).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResonanceConfig {
    /// The accelerometer sections, such as `adxl345` or `lis2dw toolhead`.
    pub chips: Vec<String>,
}

impl ResonanceConfig {
    /// `ACCELEROMETER_QUERY` for each chip: `CHIP=` names a chip with a name; the unnamed one is queried without it
    /// (`klippy/extras/adxl345.py` l.116-139).
    pub fn query_script(&self) -> String {
        let query = |chip: &String| match chip.split_once(' ') {
            Some((_, name)) => format!("{ACCELEROMETER_QUERY} CHIP={name}"),
            None => ACCELEROMETER_QUERY.to_owned(),
        };
        self.chips.iter().map(query).collect::<Vec<_>>().join("\n")
    }
}

/// The accelerometers Klipper supports (`docs/Config_Reference.md` l.1815-1965).
const ACCELEROMETERS: [&str; 6] = ["adxl345", "lis2dw", "lis3dh", "mpu9250", "icm20948", "bmi160"];

pub(super) fn resonance(settings: Option<&Value>) -> Option<ResonanceConfig> {
    let sections = settings.and_then(Value::as_object)?;
    sections.get("resonance_tester")?;
    let is_accelerometer = |name: &str| ACCELEROMETERS.contains(&name.split_once(' ').map_or(name, |(kind, _)| kind));
    let chips = sections.keys().filter(|name| is_accelerometer(name)).cloned().collect();
    Some(ResonanceConfig { chips })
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
    fn resonances_need_the_tester_and_query_each_chip_by_its_name() {
        assert_eq!(resonance(Some(&json!({ "adxl345": {} }))), None);
        let settings = json!({ "resonance_tester": {}, "adxl345": {}, "lis2dw toolhead": {}, "extruder": {} });
        let resonance = resonance(Some(&settings)).unwrap();
        assert_eq!(resonance.chips, ["adxl345", "lis2dw toolhead"]);
        assert_eq!(resonance.query_script(), "ACCELEROMETER_QUERY\nACCELEROMETER_QUERY CHIP=toolhead");
    }
}
