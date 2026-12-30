//! `SET_EXTRUDER_ROTATION_DISTANCE`: the rotation distance of an extruder at run time. Source: Klipper
//! `klippy/kinematics/extruder.py` at f7e0207 (read 2026-12-07), cited as "ex l.<n>"; `klippy/gcode.py` as "gc l.<n>".
//! Klipper keeps the value in the stepper and starts from `rotation_distance` of the config; a restart reads the file
//! again, so the fake needs no state beyond the printer (`Printer::restart` builds a new one).

use crate::gcode::CommandError;
use std::collections::BTreeMap;

/// `rotation_distance` of the Voron profiles' extruders (assumed: a typical geared direct-drive extruder).
pub const VORON_CONFIGURED: f64 = 22.6789511;
/// `rotation_distance` of the profile `basic` (assumed: 93 steps/mm of a stock bed slinger, 3200 / 93).
pub const BASIC_CONFIGURED: f64 = 34.4086022;

/// `max_extrude_only_distance` default of Klipper (ex l.169).
pub const KLIPPER_MAX_EXTRUDE_ONLY_DISTANCE: f64 = 50.0;
/// The Voron profile raises it so that a 100 mm test extrusion fits (assumed).
pub const VORON_MAX_EXTRUDE_ONLY_DISTANCE: f64 = 150.0;

/// The values the extruders have at run time; an extruder without an entry still has the configured one.
#[derive(Debug, Clone, PartialEq)]
pub struct RotationDistances {
    configured: f64,
    /// Extruder steppers whose config has another value, by name.
    own: BTreeMap<String, f64>,
    runtime: BTreeMap<String, f64>,
}

impl RotationDistances {
    pub fn new(configured: f64) -> Self {
        Self { configured, own: BTreeMap::new(), runtime: BTreeMap::new() }
    }

    pub fn with_own<'a>(mut self, own: impl IntoIterator<Item = (&'a str, f64)>) -> Self {
        self.own.extend(own.into_iter().map(|(name, value)| (name.to_owned(), value)));
        self
    }

    /// `rotation_distance` in the config of every extruder.
    pub fn configured(&self) -> f64 {
        self.configured
    }

    /// The command for `extruder` (ex l.111-131). With a `distance` it is set: 0 is an error (l.114-115), a negative
    /// one inverts the direction (l.117-121, the sign is what the command reports back); without one the value is only
    /// read. The answer is the same in both cases (l.129-131, `respond_info`, `%0.6f`).
    pub fn apply(&mut self, extruder: &str, distance: Option<f64>) -> Result<String, CommandError> {
        if let Some(distance) = distance {
            if distance == 0.0 {
                return Err(CommandError::new("Rotation distance can not be zero"));
            }
            self.runtime.insert(extruder.to_owned(), distance);
        }
        let current = self.runtime.get(extruder).or_else(|| self.own.get(extruder)).copied().unwrap_or(self.configured);
        Ok(format!("// Extruder '{extruder}' rotation distance set to {current:.6}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_reports_the_configured_value_and_a_set_value_is_kept() {
        let mut distances = RotationDistances::new(22.6789511);
        assert_eq!(
            distances.apply("extruder", None).unwrap(),
            "// Extruder 'extruder' rotation distance set to 22.678951"
        );
        assert_eq!(
            distances.apply("extruder", Some(21.5)).unwrap(),
            "// Extruder 'extruder' rotation distance set to 21.500000"
        );
        assert_eq!(
            distances.apply("extruder", None).unwrap(),
            "// Extruder 'extruder' rotation distance set to 21.500000"
        );
        assert!(distances.apply("extruder1", None).unwrap().contains("22.678951"), "other extruders keep theirs");
    }

    #[test]
    fn zero_is_an_error_and_a_negative_value_reports_its_sign() {
        let mut distances = RotationDistances::new(22.0);
        assert_eq!(distances.apply("extruder", Some(0.0)).unwrap_err().message(), "Rotation distance can not be zero");
        assert!(distances.apply("extruder", Some(-20.0)).unwrap().ends_with("-20.000000"));
    }
}
