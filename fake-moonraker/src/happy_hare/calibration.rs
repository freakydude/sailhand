//! Happy Hare's calibration: the saved values in Klipper's `save_variables` and the commands that change them.
//! Source: Happy Hare `main` at b7c0a35; "cc" is `extras/mmu/commands/mmu_calibration_commands.py`, "cm"
//! `mmu_calibration_mixins.py` beside it, "cal" `extras/mmu/unit/mmu_calibrator.py`, "bc"
//! `commands/mmu_base_command.py`. `log_error` is `!! <msg>` and leaves the command successful, `log_always` is
//! `respond_info` (`mmu_logger.py` L141-152; Klipper's `respond_info` strips each line and prefixes `// `, assumed).

use super::*;
use crate::deferred::Deferred;
use crate::gcode::{Bound, MmuCalibration, MmuCalibrationKind, float_param, int_param};

/// `UNCALIBRATED` (`mmu_constants.py`), written for a value that was never measured.
const UNCALIBRATED: f64 = -1.0;
/// Simulated seconds of a test move and of a calibration run (assumed).
const TEST_MOVE_SECONDS: f64 = 2.0;
const CALIBRATION_SECONDS: f64 = 10.0;
/// The `rotation_distance` of the hardware configuration in mm (assumed: a stock BMG gear).
const DEFAULT_GEAR_RD: f64 = 22.731_686_8;
/// What the machine really has, so that a second calibration finds the same (all assumed), per gate in mm.
const TRUE_GEAR_RD: f64 = 22.6;
const TRUE_GEAR_RD_STEP: f64 = 0.05;
const TRUE_BOWDEN_MM: f64 = 1652.3;
const TRUE_ENCODER_RESOLUTION: f64 = 1.0234;
/// Saved at the start (assumed): gear values by gate, the bowden and the encoder.
const START_GEAR_RDS: [f64; 4] = [22.7316, 22.8104, 22.6625, 22.7012];
const START_BOWDEN_MM: f64 = 1648.5;
const START_ENCODER_RESOLUTION: f64 = 1.0156;
/// The gate of a unit whose gear starts uncalibrated, where each gate has its own.
const UNCALIBRATED_GATE: usize = 2;
/// `bowden_homing_max` (`mmu_unit_parameters.py` L366) in mm.
const BOWDEN_HOMING_MAX: f64 = 2000.0;
/// `encoder_resolution` of the configuration (`mmu_encoder.py` L50).
const CONFIGURED_ENCODER_RESOLUTION: f64 = 1.0;
/// Repeats of a measurement (`REPEATS`, cc L169, L252, L370).
const REPEATS: usize = 3;
const ENDSTOP_NONE: &str = "none";
const ENDSTOP_EXTRUDER: &str = "extruder";
const ENDSTOP_COMPRESSION: &str = "filament_compression";
/// `gate_homing_endstop` (`mmu_unit_parameters.py` L332; `mmu_exit` for units without encoder is assumed).
const HOMING_ENCODER: &str = "encoder";
const HOMING_GATE_SENSOR: &str = "mmu_exit";

/// What is saved for one unit.
#[derive(Debug, Clone)]
pub(super) struct UnitValues {
    name: &'static str,
    first_gate: usize,
    gates: usize,
    variable_gear: bool,
    gear: Vec<f64>,
    bowden: Vec<f64>,
    /// `None` without an encoder; the encoder has the name of its unit (`Kconfig.encoder` L95).
    encoder: Option<f64>,
    extruder_endstop: &'static str,
}

impl UnitValues {
    fn owns(&self, gate: usize) -> bool {
        (self.first_gate..self.first_gate + self.gates).contains(&gate)
    }

    fn last_gate(&self) -> usize {
        self.first_gate + self.gates - 1
    }

    /// `target` of the save messages (cal `update_bowden_length`, `update_gear_rd`).
    fn target(&self, gate: usize, per_gate: bool) -> String {
        if per_gate { format!("gate {gate}") } else { format!("gates {}-{}", self.first_gate, self.last_gate()) }
    }
}

/// A calibration run: what it writes once it ran.
#[derive(Default)]
struct Run {
    lines: Vec<String>,
}

impl Run {
    fn info(&mut self, message: &str) {
        let lines: Vec<String> =
            message.trim().split('\n').map(|line| format!("{INFO_PREFIX}{}", line.trim())).collect();
        self.lines.push(lines.join("\n"));
    }

    fn error(&mut self, message: &str) {
        self.lines.push(format!("{ERROR_PREFIX}{message}"));
    }
}

impl HappyHare {
    /// The start values: every gate calibrated except gear of one gate per unit with a gear per gate, and the bowden
    /// of a unit with one gear for all.
    pub(super) fn start_values(&self) -> Vec<UnitValues> {
        let units: Vec<(&'static str, &'static str, usize)> = if self.has_units() {
            self.units.iter().map(|unit| (unit.name, unit.vendor, unit.gates)).collect()
        } else {
            vec![(UNIT_NAME, "ERCF", self.gates)]
        };
        let mut first_gate = 0;
        units
            .into_iter()
            .map(|(name, vendor, gates)| {
                let variable_gear = vendor_profile(vendor).variable_rotation_distances;
                let mut gear: Vec<f64> = (0..gates)
                    .map(|gate| START_GEAR_RDS[if variable_gear { gate % START_GEAR_RDS.len() } else { 0 }])
                    .collect();
                if variable_gear && gates > 1 {
                    gear[UNCALIBRATED_GATE.min(gates - 1)] = UNCALIBRATED;
                }
                let bowden = if variable_gear { START_BOWDEN_MM } else { UNCALIBRATED };
                let extruder_endstop = match (self.has_units(), self.buffer, self.encoder) {
                    (true, ..) if !variable_gear => ENDSTOP_NONE,
                    (_, BufferKind::None, true) => ENDSTOP_NONE,
                    (_, BufferKind::None | BufferKind::Tension, _) => ENDSTOP_EXTRUDER,
                    _ => ENDSTOP_COMPRESSION,
                };
                let values = UnitValues {
                    name,
                    first_gate,
                    gates,
                    variable_gear,
                    gear,
                    bowden: vec![bowden; gates],
                    encoder: self.encoder.then_some(START_ENCODER_RESOLUTION),
                    extruder_endstop,
                };
                first_gate += gates;
                values
            })
            .collect()
    }

    /// The `mmu_*` variables of `save_variables`, names in lower case (`mmu_constants.py` L331-337).
    pub fn saved_variables(&self) -> Map<String, Value> {
        let number = |value: &f64| if *value == UNCALIBRATED { json!(-1) } else { json!(value) };
        let mut variables = Map::new();
        for unit in &self.saved {
            let list = |values: &[f64]| Value::Array(values.iter().map(number).collect());
            variables.insert(format!("mmu_{}_{GEAR_SUFFIX}", unit.name), list(&unit.gear));
            variables.insert(format!("mmu_{}_{BOWDEN_SUFFIX}", unit.name), list(&unit.bowden));
            if let Some(resolution) = unit.encoder {
                variables.insert(format!("mmu_{}_{ENCODER_SUFFIX}", unit.name), json!(resolution));
            }
        }
        variables
    }

    /// The saved values survive a restart, as the file does.
    pub fn keep_saved_values(&mut self, before: &Self) {
        self.saved.clone_from(&before.saved);
    }

    /// `[mmu_unit_parameters <name>]` of each unit, and `encoder` for `[mmu_unit <name>]` of a unit with one.
    pub(super) fn parameter_sections(&self) -> Vec<(String, Value)> {
        self.saved
            .iter()
            .map(|unit| {
                (
                    format!("mmu_unit_parameters {}", unit.name),
                    json!({ "extruder_homing_endstop": unit.extruder_endstop }),
                )
            })
            .collect()
    }

    pub(super) fn calibrate(&mut self, command: MmuCalibration) -> Result<(), CommandError> {
        let line = command.line;
        let mut run = Run::default();
        let result = match command.kind {
            MmuCalibrationKind::TestMove { distance, speed } => self.test_move(&mut run, &line, distance, speed),
            MmuCalibrationKind::Gear { length, measured, reset } => {
                self.calibrate_gear(&mut run, &line, length, measured, reset)
            }
            MmuCalibrationKind::Encoder { length } => self.calibrate_encoder(&mut run, &line, length),
            MmuCalibrationKind::Gate { length, all, gate, unit } => {
                self.calibrate_gate(&mut run, &line, length, all, gate, unit)
            }
            MmuCalibrationKind::Bowden { manual, collision, bowden_length, reset } => {
                self.calibrate_bowden(&mut run, &line, manual, collision, bowden_length, reset)
            }
        };
        match result {
            Ok(seconds) if seconds > 0.0 => self.deferred.add(seconds, run.lines),
            _ => self.console.extend(run.lines),
        }
        result.map(|_| ())
    }

    pub fn take_deferred(&mut self) -> Deferred {
        std::mem::take(&mut self.deferred)
    }

    /// The index in `saved` of the unit of the selected gate.
    fn selected_values(&self) -> usize {
        usize::try_from(self.gate)
            .ok()
            .and_then(|gate| self.saved.iter().position(|unit| unit.owns(gate)))
            .unwrap_or(self.unit_selected)
    }

    fn values_of_gate(&self, gate: usize) -> usize {
        self.saved.iter().position(|unit| unit.owns(gate)).unwrap_or(0)
    }

    /// bc L347-351.
    fn refuses_bypass(&self, run: &mut Run) -> bool {
        let refused = self.tool == BYPASS && self.filament_position() != FILAMENT_POSITION_UNLOADED;
        if refused {
            run.error("Operation not possible. MMU is currently using bypass. Unload or select a different gate first");
        }
        refused
    }

    /// bc L353-357.
    fn refuses_not_homed(&self, run: &mut Run) -> bool {
        if !self.homed {
            run.error("Operation not possible. MMU selector is not homed");
        }
        !self.homed
    }

    /// bc L371-375.
    fn selected_or_refused(&self, run: &mut Run) -> Option<usize> {
        let gate = usize::try_from(self.gate).ok();
        if gate.is_none() {
            run.error("Operation not possible. No MMU gate selected");
        }
        gate
    }

    /// The gear `rotation_distance` in use for a gate (cal `get_gear_rd`).
    fn gear_rd(&self, gate: usize) -> f64 {
        let unit = &self.saved[self.values_of_gate(gate)];
        unit.gear.get(gate - unit.first_gate).copied().filter(|rd| *rd > 0.0).unwrap_or(DEFAULT_GEAR_RD)
    }

    fn true_gear_rd(&self, gate: usize) -> f64 {
        TRUE_GEAR_RD + TRUE_GEAR_RD_STEP * gate as f64
    }

    /// `mmu_test_move.py` L60-80, `mmu_misc_mixins.py` `_move_cmd` L111-131 (9961fb4f); GRIP only moves the selector.
    /// The move waits until it is over (`WAIT` 1, L125) and `SPEED` sets how long that is; without one the fake takes
    /// a fixed time (Happy Hare picks a configured speed). The encoder counts pulses in either direction
    /// (`mmu_encoder.py` L440-441).
    fn test_move(
        &mut self,
        run: &mut Run,
        line: &str,
        distance: Option<String>,
        speed: Option<String>,
    ) -> Result<f64, CommandError> {
        if self.refuses_bypass(run) {
            return Ok(0.0);
        }
        let distance = optional_float(line, "MOVE", distance, Bound::None)?.unwrap_or(100.0);
        let speed = optional_float(line, "SPEED", speed, Bound::None)?.filter(|speed| *speed > 0.0);
        self.test_moved += distance;
        if self.encoder {
            self.encoder_moved += distance.abs();
        }
        let measured = if self.saved[self.selected_values()].encoder.is_some() {
            format!(" (measured {:.1}mm)", distance.abs())
        } else {
            String::new()
        };
        run.info(&format!("Moved {distance:.2}mm{measured}"));
        run.info(&format!("Filament position: {:.2}", self.commanded_distance() + self.test_moved));
        Ok(speed.map_or(TEST_MOVE_SECONDS, |speed| distance.abs() / speed))
    }

    /// cc L71-106.
    fn calibrate_gear(
        &mut self,
        run: &mut Run,
        line: &str,
        length: Option<String>,
        measured: Option<String>,
        reset: Option<String>,
    ) -> Result<f64, CommandError> {
        if self.refuses_bypass(run) {
            return Ok(0.0);
        }
        let Some(gate) = self.selected_or_refused(run) else { return Ok(0.0) };
        let length = optional_float(line, "LENGTH", length, Bound::Above(50.0))?.unwrap_or(100.0);
        let measured = optional_float(line, "MEASURED", measured, Bound::Above(0.0))?;
        if flag_param(line, "RESET", reset)? {
            self.save_gear(run, gate, UNCALIBRATED);
            return Ok(CALIBRATION_SECONDS);
        }
        let Some(measured) = measured else {
            return Err(CommandError::new("Must specify 'MEASURED=' and optionally 'LENGTH='"));
        };
        let current = self.gear_rd(gate);
        let new = round(current * measured / length, 4);
        run.info(&format!(
            "MMU gear stepper for gate {gate} 'rotation_distance' calculated to be {new:.4} (currently: {current:.4})"
        ));
        self.save_gear(run, gate, new);
        Ok(CALIBRATION_SECONDS)
    }

    /// cal `update_gear_rd`: a shared gear also rescales the gate's bowden length.
    fn save_gear(&mut self, run: &mut Run, gate: usize, rd: f64) {
        let previous = self.gear_rd(gate);
        let index = self.values_of_gate(gate);
        let unit = &mut self.saved[index];
        let target = unit.target(gate, unit.variable_gear);
        let local = gate - unit.first_gate;
        if unit.variable_gear {
            unit.gear[local] = rd;
        } else {
            unit.gear.fill(rd);
        }
        if rd == UNCALIBRATED {
            run.info(&format!("Gear rotation distance calibration has been reset for {target}"));
            return;
        }
        run.info(&format!("Calibrated rotation distance ({rd:.4}) has been saved for {target}"));
        let bowden = unit.bowden[local];
        if !unit.variable_gear && bowden != UNCALIBRATED {
            self.save_bowden(run, gate, bowden * rd / previous, "updated");
        }
    }

    /// cal `update_bowden_length`; neither vendor of the fake has a bowden per gate.
    fn save_bowden(&mut self, run: &mut Run, gate: usize, length: f64, reason: &str) {
        let index = self.values_of_gate(gate);
        let unit = &mut self.saved[index];
        let target = unit.target(gate, false);
        if length == UNCALIBRATED {
            unit.bowden.fill(UNCALIBRATED);
            run.info(&format!("Calibrated bowden length has been reset for {target}"));
        } else {
            let length = round(length, 1);
            unit.bowden.fill(length);
            run.info(&format!("Calibrated bowden length ({length:.1}mm) has been {reason} for {target}"));
        }
    }

    /// cal `check_if_not_calibrated` (L698-845) for the steps the fake can be missing.
    fn refuses_uncalibrated(&self, run: &mut Run, index: usize, gate: Option<usize>, gear_0: bool) -> bool {
        let unit = &self.saved[index];
        let mut required = String::new();
        if gear_0 && unit.gear[0] == UNCALIBRATED {
            required.push_str(
                "\n- Use MMU_CALIBRATE_GEAR (on first gate) to calibrate gear rotation_distance for first gate of unit",
            );
        }
        if let Some(gate) = gate.filter(|gate| {
            unit.variable_gear
                && unit.owns(*gate)
                && unit.gear[*gate - unit.first_gate] == UNCALIBRATED
                && !(gear_0 && *gate == unit.first_gate)
        }) {
            let how = if unit.encoder.is_some() {
                "MMU_CALIBRATE_GEAR (with appropriate gate selected) or MMU_CALIBRATE_GATE GATE=xx"
            } else {
                "MMU_CALIBRATE_GEAR (with appropriate gate selected)"
            };
            required.push_str(&format!("\n- Use {how} to calibrate gear rotation_distance on gate: {gate}"));
        }
        if required.is_empty() {
            return false;
        }
        run.error(&format!("Warning: Calibration steps are not complete for MMU {}:\nRequired:{required}", unit.name));
        true
    }

    /// bc L389-394.
    fn refuses_without_encoder(&self, run: &mut Run, index: usize) -> bool {
        let missing = self.saved[index].encoder.is_none();
        if missing {
            run.error(&format!("No encoder fitted to {}", self.saved[index].name));
        }
        missing
    }

    /// cc L153-197, cm `_calibrate_encoder` L234-312.
    fn calibrate_encoder(&mut self, run: &mut Run, line: &str, length: Option<String>) -> Result<f64, CommandError> {
        let index = self.selected_values();
        let gate = usize::try_from(self.gate).ok();
        if self.refuses_without_encoder(run, index)
            || self.refuses_bypass(run)
            || self.refuses_uncalibrated(run, index, gate, false)
        {
            return Ok(0.0);
        }
        let length = optional_float(line, "LENGTH", length, Bound::Above(0.0))?.unwrap_or(400.0);
        if gate.is_some_and(|gate| self.gate_status.get(gate) == Some(&GATE_EMPTY)) {
            run.error("MMU issue: Filament not detected in encoder. Ensure filament is available and try again");
            return Ok(CALIBRATION_SECONDS);
        }
        let current = self.saved[index].encoder.unwrap_or(CONFIGURED_ENCODER_RESOLUTION);
        let counts = (length / TRUE_ENCODER_RESOLUTION).round();
        run.info(&format!("Calibrating over {length:.1}mm..."));
        // Happy Hare indents these with `UI_SPACE` (cm L262, L266), which `strip` removes again.
        for _ in 0..REPEATS {
            run.info(&format!("+ counts: {counts}"));
            run.info(&format!("- counts: {counts}"));
        }
        let statistics = format!("mean={counts:.2} stdev=0.00 min={counts} max={counts} range=0");
        run.info(&format!("Load direction:   {statistics}\nUnload direction: {statistics}"));
        let resolution = length / counts;
        run.info(&format!(
            "Before calibration measured length: {:.2}mm\nCalculated resolution of the encoder: {resolution:.4} (currently: {current:.4})",
            counts * current
        ));
        self.saved[index].encoder = Some(round(resolution, 4));
        run.info("Encoder calibration has been saved");
        Ok(CALIBRATION_SECONDS)
    }

    /// cc L242-303.
    fn calibrate_gate(
        &mut self,
        run: &mut Run,
        line: &str,
        length: Option<String>,
        all: Option<String>,
        gate: Option<String>,
        unit: Option<String>,
    ) -> Result<f64, CommandError> {
        if self.refuses_not_homed(run) || self.refuses_bypass(run) {
            return Ok(0.0);
        }
        let Some(selected) = self.selected_or_refused(run) else { return Ok(0.0) };
        let length = optional_float(line, "LENGTH", length, Bound::Above(0.0))?.unwrap_or(400.0);
        let all = flag_param(line, "ALL", all)?;
        let gate = gate.map(|text| int_param(line, "GATE", &text, 0)).transpose()?;
        if gate.is_some_and(|gate| gate as usize >= self.gates) {
            let maximum = self.gates - 1;
            return Err(CommandError::new(format!("Error on '{line}': GATE must have maximum of {maximum}")));
        }
        let gate = gate.map_or(selected, |gate| gate as usize);
        let index = if all { self.unit_by_parameter(unit.as_deref())? } else { self.values_of_gate(gate) };
        if self.refuses_without_encoder(run, index) {
            return Ok(0.0);
        }
        let first_gate = self.saved[index].first_gate;
        let gates = if all { (first_gate..first_gate + self.saved[index].gates).collect() } else { vec![gate] };
        if self.loaded {
            self.unload()?;
        }
        if all {
            run.info("Start the complete calibration of ancillary gates...");
        }
        for gate in gates {
            if !self.calibrate_one_gate(run, gate, length) {
                return Ok(CALIBRATION_SECONDS);
            }
        }
        if all {
            run.info("Phew! End of auto gate calibration");
        }
        Ok(CALIBRATION_SECONDS)
    }

    /// bc L198-233.
    fn unit_by_parameter(&self, unit: Option<&str>) -> Result<usize, CommandError> {
        match unit {
            Some(wanted) => self
                .saved
                .iter()
                .position(|unit| unit.name == wanted)
                .or_else(|| wanted.parse().ok().filter(|index| *index < self.saved.len()))
                .ok_or_else(|| CommandError::new(format!("Unknown UNIT '{wanted}'"))),
            None if self.saved.len() == 1 => Ok(0),
            None => Err(CommandError::new("UNIT parameter is required because more than one MMU unit is configured.")),
        }
    }

    /// The load into the gate fails on an empty one (`mmu_filament_movement.py` `_home_to_gate` L546-562).
    fn loads_into_gate(&self, run: &mut Run, gate: usize, context: &str) -> bool {
        if self.gate_status[gate] != GATE_EMPTY {
            return true;
        }
        let why = if self.saved[self.values_of_gate(gate)].encoder.is_some() {
            "(encoder didn't report enough movement)".to_owned()
        } else {
            format!("(gate endstop '{HOMING_GATE_SENSOR}' didn't trigger)")
        };
        run.error(&format!(
            "MMU issue: {context}\nCouldn't pick up filament at gate {gate} {why}\nGate marked as empty. Use \
             'MMU_GATE_MAP GATE={gate} AVAILABLE=1' to reset"
        ));
        false
    }

    /// cm `_calibrate_gate` L314-412; `false` if it failed, which ends the command.
    fn calibrate_one_gate(&mut self, run: &mut Run, gate: usize, length: f64) -> bool {
        self.select(gate);
        if !self.loads_into_gate(run, gate, &format!("Calibration for gate {gate} failed. Aborting, because:")) {
            return false;
        }
        let index = self.values_of_gate(gate);
        let (name, first_gate) = (self.saved[index].name, self.saved[index].first_gate);
        let reference = gate == first_gate;
        let what = if gate > 0 && !reference { "Calibrating" } else { "Validating calibration of" };
        run.info(&format!("{what} gate {gate} over {length:.1}mm..."));
        if reference {
            run.info(&format!(
                "Gate 0 on {name} is calibrated with MMU_CALIBRATE_GEAR and manual measurement, so this will run as a \
                 validation that encoder is calibrated correctly"
            ));
        }
        let current = self.gear_rd(gate);
        let measured = length * self.true_gear_rd(gate) / current;
        let counts = (measured / TRUE_ENCODER_RESOLUTION).round();
        for _ in 0..REPEATS {
            run.info(&format!("+ measured: {measured:.1}mm (counts: {counts})"));
            run.info(&format!("- measured: {measured:.1}mm (counts: {counts})"));
        }
        let statistics = format!("mean={measured:.2} stdev=0.00 min={measured:.2} max={measured:.2} range=0.00");
        run.info(&format!("Load direction:   {statistics}\nUnload direction: {statistics}"));
        let ratio = measured / length;
        let new = round(ratio * current, 4);
        run.info(&format!(
            "Calibration move of {} x {length:.1}mm, average encoder measurement: {measured:.1}mm - Ratio is \
             {ratio:.4}\nCalculated gate {gate} rotation_distance: {new:.4} (currently: {current:.4})",
            REPEATS * 2
        ));
        if !reference {
            let first = self.gear_rd(first_gate);
            if (first * 0.8..first * 1.2).contains(&new) {
                self.save_gear(run, gate, new);
            } else {
                run.info(&format!(
                    "Calibration ignored because it is not considered valid (>20% difference from reference gate \
                     {first_gate})"
                ));
            }
        }
        true
    }

    /// cc L355-475 and the three methods of cm L38-232.
    fn calibrate_bowden(
        &mut self,
        run: &mut Run,
        line: &str,
        manual: Option<String>,
        collision: Option<String>,
        bowden_length: Option<String>,
        reset: Option<String>,
    ) -> Result<f64, CommandError> {
        if self.refuses_not_homed(run) || self.refuses_bypass(run) {
            return Ok(0.0);
        }
        // bc L359-363.
        if self.filament_position() != FILAMENT_POSITION_UNLOADED {
            run.error("Operation not possible. Filament is loaded");
            return Ok(0.0);
        }
        let Some(gate) = self.selected_or_refused(run) else { return Ok(0.0) };
        let manual = flag_param(line, "MANUAL", manual)?;
        let collision = flag_param(line, "COLLISION", collision)?;
        if flag_param(line, "RESET", reset)? {
            self.save_bowden(run, gate, UNCALIBRATED, "saved");
            return Ok(CALIBRATION_SECONDS);
        }
        let index = self.values_of_gate(gate);
        if self.refuses_uncalibrated(run, index, Some(gate), true) {
            return Ok(0.0);
        }
        let unit = &self.saved[index];
        let endstop = unit.extruder_endstop;
        let has_encoder = unit.encoder.is_some();
        let has_sensor = endstop == ENDSTOP_EXTRUDER || endstop == ENDSTOP_COMPRESSION;
        if !has_encoder && !has_sensor && !manual && !collision {
            run.info(
                "No encoder or extruder entry sensor available.\nUse manual calibration method:\n- With gate \
                 selected, manually load filament all the way to the extruder gear\n- Then run 'MMU_CALIBRATE_BOWDEN \
                 MANUAL=1 BOWDEN_LENGTH=xxx' where BOWDEN_LENGTH is GREATER than your real length",
            );
            return Ok(0.0);
        }
        let by_collision = !manual && (collision || !has_sensor);
        let approximate = optional_float(line, "BOWDEN_LENGTH", bowden_length, Bound::Above(0.0))?;
        if by_collision {
            if approximate.is_none() {
                return Err(CommandError::new(
                    "Must specify 'BOWDEN_LENGTH=x' where x is slightly LESS than your estimated bowden length to give \
                     room for homing",
                ));
            }
            if !has_encoder {
                return Err(CommandError::new(
                    "Collision calibration requires an encoder. Use sensor or manual calibration instead",
                ));
            }
        } else if approximate.is_none() {
            run.info(&format!(
                "BOWDEN_LENGTH not specified, using 'bowden_homing_max' of {BOWDEN_HOMING_MAX:.1}mm as the homing limit"
            ));
        }
        let reference =
            if has_encoder { HOMING_ENCODER.to_uppercase() } else { format!("{HOMING_GATE_SENSOR} sensor") };
        let length = TRUE_BOWDEN_MM;
        if manual {
            let gate_endstop = if has_encoder { HOMING_ENCODER } else { HOMING_GATE_SENSOR };
            run.info(&format!(
                "Calibrating bowden length on gate {gate} (manual method) using {reference} as gate reference point"
            ));
            run.info(&format!("Finding {gate_endstop} endstop position..."));
            run.info(&format!("Filament homed back to gate after {length:.1}mm movement"));
        } else {
            let failed = format!("Calibration of bowden length on gate {gate} failed. Aborting because:");
            if by_collision {
                run.info(&format!(
                    "Calibrating bowden length on gate {gate} using {reference} as gate reference point and encoder \
                     collision detection"
                ));
            } else {
                run.info(&format!(
                    "Calibrating bowden length for gate {gate} using {reference} as gate reference point and \
                     {endstop} as extruder homing point"
                ));
            }
            if !self.loads_into_gate(run, gate, &failed) {
                return Ok(CALIBRATION_SECONDS);
            }
            if by_collision {
                for attempt in 1..=REPEATS {
                    run.info(&format!("Finding extruder gear position (try #{attempt} of {REPEATS})..."));
                    let rule = "-------------------------------------------------";
                    run.info(&format!(
                        "{rule}\nPass #{attempt}: Bowden measured {length:.1}mm by reverse homing to gate\n{rule}\n"
                    ));
                }
            } else {
                let encoder = if has_encoder { format!("\n(encoder measured {length:.1}mm)") } else { String::new() };
                run.info(&format!("Filament homed to extruder after {length:.1}mm movement{encoder}"));
            }
        }
        // cc L456-462; the clog detection length is 2 % of the bowden, at least 8 mm (cal `calc_clog_detection_length`).
        let clog = if has_encoder {
            format!(
                ". Recommended flowguard_encoder_max_motion (clog detection length): {:.1}mm",
                round(length * 0.02, 1).max(8.0)
            )
        } else {
            String::new()
        };
        run.info(&format!("Calibrated bowden length is {length:.1}mm{clog}"));
        self.save_bowden(run, gate, length, "saved");
        Ok(CALIBRATION_SECONDS)
    }
}

const GEAR_SUFFIX: &str = "gear_rotation_distances";
const BOWDEN_SUFFIX: &str = "bowden_lengths";
const ENCODER_SUFFIX: &str = "encoder_resolution";

/// Happy Hare changes the dictionary of `save_variables` in place, so Klipper's comparison sees no difference
/// (`klippy/webhooks.py` `_do_query`): whether two `variables` differ only in Happy Hare's calibration.
pub(crate) fn only_calibration_differs(before: &Value, after: &Value) -> bool {
    let without = |variables: &Value| {
        let mut others = variables.as_object().cloned().unwrap_or_default();
        others.retain(|key, _| {
            !(key.starts_with("mmu_")
                && [GEAR_SUFFIX, BOWDEN_SUFFIX, ENCODER_SUFFIX].iter().any(|suffix| key.ends_with(suffix)))
        });
        others
    };
    without(before) == without(after)
}

/// A parameter that may be left out.
fn optional_float(line: &str, name: &str, text: Option<String>, bound: Bound) -> Result<Option<f64>, CommandError> {
    text.map(|text| float_param(line, name, &text, bound)).transpose()
}

/// `get_int(name, 0, minval=0, maxval=1)`.
fn flag_param(line: &str, name: &str, text: Option<String>) -> Result<bool, CommandError> {
    let value = text.map(|text| int_param(line, name, &text, 0)).transpose()?.unwrap_or(0);
    if value > 1 {
        return Err(CommandError::new(format!("Error on '{line}': {name} must have maximum of 1")));
    }
    Ok(value == 1)
}
