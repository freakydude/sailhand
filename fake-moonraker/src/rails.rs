//! The rails' stepper sections of `configfile.settings` (`stepper_x`, `stepper_y`, `stepper_z`, and `stepper_z1..3`
//! on a quad gantry). Sailhand finds the steppers to buzz by `step_pin` and offers `QUERY_ENDSTOPS` when a rail has an
//! `endstop_pin`. Klipper's `settings` lists every option as a string (`configfile.py` `get_status`), pins as written.
//!
//! Pins are copied from Klipper's example configs at f7e0207 (read 2026-12-08), assumed to fit the profile:
//! - quad gantry (the Voron profiles): `config/kit-voron2-250mm.cfg` l.45-123 (`[stepper_x]` l.45-54, `[stepper_y]`
//!   l.62-71, `[stepper_z]` l.79-88, `[stepper_z1]` l.99-103, `[stepper_z2]` l.109-113, `[stepper_z3]` l.119-123). The
//!   Z rails sit on the second MCU `z:` there; the fake has no such MCU, the prefix is kept as written.
//! - other profiles (`basic`, `bltouch`): `config/generic-bigtreetech-skr-v1.4.cfg` l.7-35 (`[stepper_x]` l.7-13,
//!   `[stepper_y]` l.18-24, `[stepper_z]` l.29-35).
//!
//! A rail has one endstop, named after the rail (`klippy/stepper.py` l.339: `lookup_endstop(self.endstop_pin,
//! self.name)`), so `stepper_z1..3` (extra steppers without `endstop_pin`, `add_stepper` l.434-444 and
//! `add_stepper_from_config` l.445-447) add none to `QUERY_ENDSTOPS`; they use the rail's endstop. A probe that homes Z
//! is the Z endstop as `probe:z_virtual_endstop` (`probe.py` l.208-242 `HomingViaProbeHelper`; written as
//! `endstop_pin` in `printer-artillery-sidewinder-x2-2022.cfg` l.42 and `...-x3-plus-2024.cfg` l.82). Such a rail has no
//! `position_endstop` in the file (`stepper.py` l.340-341: the helper's `get_position_endstop`).

use serde_json::{Map, Value, json};

/// The Z endstop of a probe that homes Z (the Sidewinder examples, see above).
pub const PROBE_Z_ENDSTOP: &str = "probe:z_virtual_endstop";

/// (section, step_pin, dir_pin, enable_pin, endstop_pin) of a rail stepper.
type Pins = (&'static str, &'static str, &'static str, &'static str, Option<&'static str>);

/// `kit-voron2-250mm.cfg` (the Z endstop pin is l.88; replaced by the probe where the probe homes Z).
const QUAD_GANTRY: [Pins; 6] = [
    ("stepper_x", "PF0", "!PF1", "!PD7", Some("^PE4")),
    ("stepper_y", "PF6", "!PF7", "!PF2", Some("^PJ0")),
    ("stepper_z", "z:PF0", "!z:PF1", "!z:PD7", Some("^!z:PD3")),
    ("stepper_z1", "z:PF6", "z:PF7", "!z:PF2", None),
    ("stepper_z2", "z:PL3", "!z:PL1", "!z:PK0", None),
    ("stepper_z3", "z:PA4", "z:PA6", "!z:PA2", None),
];

/// `generic-bigtreetech-skr-v1.4.cfg`.
const THREE_AXES: [Pins; 3] = [
    ("stepper_x", "P2.2", "P2.6", "!P2.1", Some("!P1.29")),
    ("stepper_y", "P0.19", "P0.20", "!P2.8", Some("!P1.28")),
    ("stepper_z", "P0.22", "!P2.11", "!P0.21", Some("!P1.27")),
];

fn pins(quad_gantry: bool) -> Vec<Pins> {
    if quad_gantry { QUAD_GANTRY.to_vec() } else { THREE_AXES.to_vec() }
}

/// The names of the rails' steppers.
pub fn names(quad_gantry: bool) -> Vec<&'static str> {
    pins(quad_gantry).into_iter().map(|(name, ..)| name).collect()
}

/// The sections; `probe_homes_z` puts the probe's virtual endstop on `stepper_z`.
pub fn config_sections(quad_gantry: bool, probe_homes_z: bool) -> Map<String, Value> {
    pins(quad_gantry)
        .into_iter()
        .map(|(name, step, dir, enable, endstop)| {
            let mut section = json!({ "step_pin": step, "dir_pin": dir, "enable_pin": enable });
            let endstop = if name == "stepper_z" && probe_homes_z { Some(PROBE_Z_ENDSTOP) } else { endstop };
            if let Some(endstop) = endstop {
                section["endstop_pin"] = json!(endstop);
            }
            (name.to_owned(), section)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quad_gantry_has_four_z_steppers_and_one_z_endstop() {
        let sections = config_sections(true, true);
        assert_eq!(names(true), ["stepper_x", "stepper_y", "stepper_z", "stepper_z1", "stepper_z2", "stepper_z3"]);
        assert_eq!(sections["stepper_z"]["endstop_pin"], PROBE_Z_ENDSTOP);
        assert!(sections["stepper_z1"].get("endstop_pin").is_none());
        assert_eq!(sections["stepper_x"]["endstop_pin"], "^PE4");
    }

    #[test]
    fn a_physical_z_endstop_keeps_its_pin() {
        let sections = config_sections(false, false);
        assert_eq!(sections.len(), 3);
        assert_eq!(sections["stepper_z"]["endstop_pin"], "!P1.27");
        assert_eq!(sections["stepper_z"]["step_pin"], "P0.22");
    }
}
