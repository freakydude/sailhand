//! What Happy Hare has calibrated per unit, and what a unit needs at all (`main` at b7c0a35).
//!
//! The values are in Klipper's `[save_variables]` under names with the unit in them (`mmu_utils.py` `namespace`,
//! `mmu_constants.py` L331-337). Happy Hare changes that dictionary in place, and Klipper finds changes by comparing
//! with the same dictionary (`klippy/webhooks.py` `_do_query`): a subscription never reports them. The session asks for
//! them after a calibration and when the helper opens.

use super::MmuUnit;
use crate::sources::fields::{count, flag, section, text};
use serde_json::{Value, json};

const SAVE_VARIABLES_OBJECT: &str = "save_variables";
const VARIABLES: &str = "variables";
const GEAR_VARIABLE: &str = "gear_rotation_distances";
const BOWDEN_VARIABLE: &str = "bowden_lengths";
const ENCODER_VARIABLE: &str = "encoder_resolution";
/// `extruder_homing_endstop` values with a sensor at the extruder, which measure the bowden without a collision
/// (`mmu_calibration_commands.py` L387-397).
const EXTRUDER_SENSORS: [&str; 3] = ["extruder", "filament_compression", "mmu_gear_touch"];

/// The calibration of one unit; the lists follow its gates, `None` where nothing is calibrated.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UnitCalibration {
    /// The name of the unit, the `UNIT=` of its commands.
    pub unit: String,
    pub first_gate: usize,
    pub num_gates: usize,
    /// Rotation distance of the gear in mm.
    pub gear: Vec<Option<f64>>,
    /// Bowden length in mm.
    pub bowden: Vec<Option<f64>>,
    /// Encoder resolution in mm per pulse, by gate; empty without an encoder.
    pub encoder: Vec<Option<f64>>,
    /// Each gate has a rotation distance of its own; otherwise one counts for the unit.
    pub gear_per_gate: bool,
    /// Each gate has a bowden length of its own; otherwise one counts for the unit.
    pub bowden_per_gate: bool,
    /// The unit has a bowden to calibrate (`require_bowden_move`).
    pub has_bowden: bool,
    /// A sensor at the extruder ends the bowden measurement.
    pub has_extruder_sensor: bool,
}

impl UnitCalibration {
    pub fn contains(&self, gate: usize) -> bool {
        (self.first_gate..self.first_gate + self.num_gates).contains(&gate)
    }

    pub fn has_encoder(&self) -> bool {
        !self.encoder.is_empty()
    }

    /// Without a sensor at the extruder the encoder notices the filament hitting the gears; Happy Hare then wants a
    /// `BOWDEN_LENGTH` slightly below the real one (`mmu_calibration_commands.py` L409-413).
    pub fn bowden_by_collision(&self) -> bool {
        !self.has_extruder_sensor && self.has_encoder()
    }

    pub fn gear_of(&self, gate: usize) -> Option<f64> {
        self.of_gate(&self.gear, gate)
    }

    pub fn bowden_of(&self, gate: usize) -> Option<f64> {
        self.of_gate(&self.bowden, gate)
    }

    pub fn encoder_of(&self, gate: usize) -> Option<f64> {
        self.of_gate(&self.encoder, gate)
    }

    fn of_gate(&self, values: &[Option<f64>], gate: usize) -> Option<f64> {
        *values.get(gate.checked_sub(self.first_gate)?)?
    }
}

/// The calibration of each unit that has a name (Happy Hare 4 and newer).
pub(super) fn read_calibration(
    machine: &Value,
    settings: &Value,
    saved: Option<&Value>,
    units: &[MmuUnit],
) -> Vec<UnitCalibration> {
    let variables = saved.and_then(|saved| saved.get(VARIABLES)).unwrap_or(&Value::Null);
    units
        .iter()
        .filter(|unit| !unit.name.is_empty())
        .filter_map(|unit| {
            let reported = reported_unit(machine, unit)?;
            let encoders = encoder_names(settings, unit);
            let parameters = section(settings, "mmu_unit_parameters ", &unit.name);
            let endstop = parameters.map_or_default(|values| text(values, "extruder_homing_endstop"));
            Some(UnitCalibration {
                unit: unit.name.clone(),
                first_gate: unit.first_gate,
                num_gates: unit.num_gates,
                gear: read_list(variables, &unit.name, GEAR_VARIABLE, unit.num_gates),
                bowden: read_list(variables, &unit.name, BOWDEN_VARIABLE, unit.num_gates),
                encoder: (0..if encoders.is_empty() { 0 } else { unit.num_gates })
                    .map(|gate| {
                        let name = encoders.get(gate).or_else(|| encoders.first())?;
                        calibrated(variable(variables, name, ENCODER_VARIABLE)?)
                    })
                    .collect(),
                gear_per_gate: flag(reported, "variable_rotation_distances"),
                bowden_per_gate: flag(reported, "variable_bowden_lengths"),
                has_bowden: flag(reported, "require_bowden_move"),
                has_extruder_sensor: EXTRUDER_SENSORS.contains(&endstop),
            })
        })
        .collect()
}

fn reported_unit<'a>(machine: &'a Value, unit: &MmuUnit) -> Option<&'a Value> {
    let units = machine.as_object()?.iter().filter(|(key, _)| key.starts_with("unit_"));
    units.map(|(_, reported)| reported).find(|reported| text(reported, "name") == unit.name)
}

/// `encoder` of `[mmu_unit <name>]`: one name for all gates or one per gate (`mmu_unit.py` L510-540). Klipper lists it
/// as a list, or as text where another reader took it so.
fn encoder_names(settings: &Value, unit: &MmuUnit) -> Vec<String> {
    match section(settings, "mmu_unit ", &unit.name).and_then(|options| options.get("encoder")) {
        Some(Value::Array(names)) => names.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        Some(Value::String(names)) => {
            names.split(',').map(str::trim).filter(|name| !name.is_empty()).map(str::to_owned).collect()
        }
        _ => Vec::new(),
    }
}

/// `mmu_<owner>_<name>` of the saved variables; Klipper keeps their names in lower case (`save_variables.py`).
fn variable<'a>(variables: &'a Value, owner: &str, name: &str) -> Option<&'a Value> {
    let key = format!("mmu_{owner}_{name}");
    variables.get(&key).or_else(|| variables.get(key.to_lowercase()))
}

fn read_list(variables: &Value, unit: &str, name: &str, gates: usize) -> Vec<Option<f64>> {
    let saved = variable(variables, unit, name).and_then(Value::as_array);
    (0..gates).map(|gate| calibrated(saved?.get(gate)?)).collect()
}

/// Happy Hare writes -1 for "not calibrated", older files 0 (`mmu_calibrator.py` L132).
fn calibrated(value: &Value) -> Option<f64> {
    value.as_f64().filter(|value| *value > 0.0)
}

/// Parameters of `printer.objects.query` for the saved values alone.
pub fn saved_values_query() -> Value {
    json!({ "objects": { SAVE_VARIABLES_OBJECT: [VARIABLES] } })
}

/// Parameters of `printer.objects.query` for what a calibration changed, with the gate it ran on and its encoder.
pub fn query_after_calibration() -> Value {
    json!({ "objects": {
        SAVE_VARIABLES_OBJECT: [VARIABLES], "mmu": ["gate", "encoder"], "mmu_machine": null
    } })
}

/// The encoder's position in an answer of [`query_after_calibration`]; `None` without an encoder.
pub fn encoder_position(status: &Value) -> Option<f64> {
    read_encoder_position(status.get("mmu")?)
}

/// `encoder.encoder_pos` of the object `mmu`; `encoder` is `null` without one (`unit/mmu_encoder.py` `get_status`
/// L471-473 at 9961fb4f).
pub(super) fn read_encoder_position(mmu: &Value) -> Option<f64> {
    mmu.get("encoder")?.get("encoder_pos")?.as_f64()
}

/// The saved values of an answer, as the change of the subscribed object they are.
pub fn saved_values_of(status: &Value) -> Option<Value> {
    Some(json!({ SAVE_VARIABLES_OBJECT: status.get(SAVE_VARIABLES_OBJECT)? }))
}

/// What the answer of [`query_after_calibration`] holds for one gate.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GateValues {
    pub gear: Option<f64>,
    pub bowden: Option<f64>,
    /// Only where the machine has a single encoder: the answer does not tell which one a gate uses.
    pub encoder: Option<f64>,
}

/// The gate Happy Hare had selected when the script finished.
pub fn selected_gate(status: &Value) -> Option<usize> {
    count(status.get("mmu")?, "gate")
}

pub fn values_of_gate(status: &Value, gate: usize) -> Option<GateValues> {
    let variables = status.get(SAVE_VARIABLES_OBJECT)?.get(VARIABLES)?;
    let units = status.get("mmu_machine")?.as_object()?.iter().filter(|(key, _)| key.starts_with("unit_"));
    let (unit, local) = units.map(|(_, unit)| unit).find_map(|unit| {
        let local = gate.checked_sub(count(unit, "first_gate")?)?;
        (local < count(unit, "num_gates")?).then_some((unit, local))
    })?;
    let of = |name| calibrated(variable(variables, text(unit, "name"), name)?.get(local)?);
    let mut encoders =
        variables.as_object()?.iter().filter(|(key, _)| key.starts_with("mmu_") && key.ends_with(ENCODER_VARIABLE));
    let encoder = encoders.next().filter(|_| encoders.next().is_none()).and_then(|(_, value)| calibrated(value));
    Some(GateValues { gear: of(GEAR_VARIABLE), bowden: of(BOWDEN_VARIABLE), encoder })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine() -> Value {
        json!({ "num_units": 2,
            "unit_0": { "name": "Turtle", "first_gate": 0, "num_gates": 2, "variable_rotation_distances": true,
                "variable_bowden_lengths": false, "require_bowden_move": true },
            "unit_1": { "name": "ercf", "first_gate": 2, "num_gates": 2, "variable_rotation_distances": true,
                "variable_bowden_lengths": true, "require_bowden_move": true } })
    }

    fn saved() -> Value {
        json!({ "variables": {
            "mmu_turtle_gear_rotation_distances": [22.5, -1],
            "mmu_turtle_bowden_lengths": [-1, -1],
            "mmu_ercf_gear_rotation_distances": [21.0, 21.25],
            "mmu_ercf_bowden_lengths": [700.5, 0],
            "mmu_wheel_encoder_resolution": 0.9
        } })
    }

    #[test]
    fn each_unit_has_its_saved_values_and_its_needs() {
        let settings = json!({
            "mmu_unit ercf": { "encoder": ["wheel"] },
            "mmu_unit_parameters turtle": { "extruder_homing_endstop": "extruder" }
        });
        let unit =
            |name: &str, first_gate| MmuUnit { name: name.into(), first_gate, num_gates: 2, ..MmuUnit::default() };
        let units = [unit("Turtle", 0), unit("ercf", 2)];
        let read = read_calibration(&machine(), &settings, Some(&saved()), &units);
        assert_eq!(read[0].gear, [Some(22.5), None]);
        assert_eq!((read[0].bowden_of(0), read[0].has_encoder(), read[0].bowden_by_collision()), (None, false, false));
        assert_eq!((read[1].gear_of(3), read[1].bowden_of(2), read[1].bowden_of(3)), (Some(21.25), Some(700.5), None));
        assert_eq!((read[1].encoder_of(3), read[1].bowden_by_collision()), (Some(0.9), true));
        assert_eq!(read[1].gear_of(0), None, "another unit's gate");
    }

    #[test]
    fn the_answer_after_a_calibration_is_read_by_gate() {
        let status = json!({ "save_variables": saved(), "mmu": { "gate": 2 }, "mmu_machine": machine() });
        assert_eq!(selected_gate(&status), Some(2));
        let expected = GateValues { gear: Some(21.0), bowden: Some(700.5), encoder: Some(0.9) };
        assert_eq!(values_of_gate(&status, 2), Some(expected));
        assert_eq!(values_of_gate(&status, 9), None);
        assert_eq!(selected_gate(&json!({ "mmu": { "gate": -2 } })), None, "the bypass is no gate");
    }

    #[test]
    fn the_encoder_position_is_asked_with_the_gate_and_read() {
        assert_eq!(query_after_calibration()["objects"]["mmu"], json!(["gate", "encoder"]));
        let status = json!({ "mmu": { "gate": 0, "encoder": { "encoder_pos": 449.8 } } });
        assert_eq!(encoder_position(&status), Some(449.8));
        assert_eq!(encoder_position(&json!({ "mmu": { "gate": 0, "encoder": null } })), None);
        assert_eq!(encoder_position(&json!({})), None);
    }
}
