//! The commands of the setup helpers on the printer: rotation distance, resonances and the hardware check. The
//! logic and its sources are in `rotation_distance.rs`, `resonances.rs` and `hardware_check.rs`; this part gives them
//! the printer's state (homing, position, extruders, profile) and takes the lines they write.

use super::*;
use crate::afc::Afc;
use crate::calibration::CalibrationCommand;
use crate::endstop_phase::EndstopPhases;
use crate::gcode::{Bound, SetupCommand, float_param, int_param};
use crate::hardware_check::{self, ProbeKind};
use crate::load_cell::{self, LoadCell, Reply};
use crate::resonances::{self, ShaperRequest};
use crate::rotation_distance::RotationDistances;
use crate::{bed_tilt, bltouch, endstop_phase};

/// Klipper's answer to a command no module registered (`gcode.py`), as the calibration commands give it.
fn unknown_command(name: &str) -> CommandError {
    CommandError::new(format!("Unknown command:\"{name}\""))
}

/// Step distance of the XY and Z steppers in mm, for the `mcu:` line of `GET_POSITION` (assumed: 40 mm per turn and 8 mm
/// per turn at 200 full steps and 16 microsteps).
const STEP_DISTANCE_XY: f64 = 0.0125;
const STEP_DISTANCE_Z: f64 = 0.0025;

/// What the setup commands keep between two commands.
#[derive(Debug, Clone)]
pub(super) struct SetupState {
    pub(super) rotation_distances: RotationDistances,
    /// `query_endstops.last_query` is filled only after a query (`query_endstops.py` l.22-23, 34-42).
    endstops_queried: bool,
    /// `probe.last_query` (`probe.py` l.72, 82): the state `QUERY_PROBE` read last.
    probe_last_query: bool,
    /// `probe.last_probe_position` (`probe.py` l.52, 73, 90-92): the bed position of the last `PROBE`.
    probe_last_position: [f64; 4],
    /// `probe_accuracy.samples` (`probe_accuracy.py` l.12, l.62-63): empty until a `PROBE_ACCURACY` has run through.
    probe_accuracy_samples: Vec<[f64; 4]>,
    /// Simulated seconds the answer of the script has to wait (a buzz, a resonance test, probing).
    wait_seconds: f64,
    /// Homings of the rails since the start (`endstop_phase.py`).
    pub(super) endstop_phase: EndstopPhases,
    /// `[load_cell_probe]`, on the profile that has one.
    load_cell: Option<LoadCell>,
}

impl SetupState {
    /// A homing of the rails; Z feeds the endstop phase statistics.
    pub(super) fn note_home(&mut self, z_homed: bool) {
        self.endstop_phase.note_home(z_homed);
    }

    /// The answer of the script waits this long as well.
    pub(super) fn add_wait(&mut self, seconds: f64) {
        self.wait_seconds += seconds;
    }

    pub(super) fn new(profile: &MachineProfile, afc: Option<&Afc>) -> Self {
        let lanes = afc.into_iter().flat_map(Afc::extruder_steppers);
        Self {
            rotation_distances: RotationDistances::new(profile.rotation_distance).with_own(lanes),
            endstops_queried: false,
            probe_last_query: false,
            probe_last_position: hardware_check::INITIAL_PROBE_POSITION,
            probe_accuracy_samples: Vec::new(),
            wait_seconds: 0.0,
            endstop_phase: EndstopPhases::default(),
            load_cell: profile.load_cell.then(|| LoadCell::new(profile.load_cell_fresh)),
        }
    }
}

impl Printer {
    pub(super) fn apply_setup(&mut self, command: SetupCommand) -> Result<(), CommandError> {
        match command {
            SetupCommand::ExtruderRotationDistance { line, extruder, distance } => {
                self.set_rotation_distance(&line, extruder.as_deref(), distance.as_deref())
            }
            SetupCommand::ForceMove { line, stepper, distance, velocity, accel } => {
                self.force_move(&line, stepper.as_deref(), [distance, velocity, accel])
            }
            SetupCommand::StepperEnable { stepper } => {
                let names = self.stepper_names();
                if names.contains(&stepper) { Ok(()) } else { Err(super::mux_error(&stepper, "STEPPER", &names)) }
            }
            SetupCommand::StepperBuzz { line, stepper } => {
                let names = self.stepper_names();
                self.setup.wait_seconds += hardware_check::stepper_buzz(stepper.as_deref(), &line, &names)?;
                Ok(())
            }
            SetupCommand::QueryEndstops => {
                self.setup.endstops_queried = true;
                self.responses.push(hardware_check::query_endstops_line());
                Ok(())
            }
            SetupCommand::QueryProbe => {
                let kind = self.probe_kind("QUERY_PROBE")?;
                let (line, triggered) = hardware_check::query_probe(kind)?;
                self.setup.probe_last_query = triggered;
                self.responses.push(line);
                Ok(())
            }
            SetupCommand::Probe => {
                let kind = self.probe_kind("PROBE")?;
                let outcome = hardware_check::probe(kind, self.homed, self.position)?;
                self.setup.probe_last_position = outcome.position;
                self.responses.extend(outcome.lines);
                self.position[2] = hardware_check::probe_end_z(self.trigger_z_offset(kind));
                self.setup.wait_seconds += 2.0;
                Ok(())
            }
            SetupCommand::ProbeAccuracy { line, samples } => self.probe_accuracy(&line, samples.as_deref()),
            SetupCommand::AccelerometerQuery { chip } => {
                self.require_resonance_tester("ACCELEROMETER_QUERY")?;
                self.responses.push(resonances::accelerometer_query(chip.as_deref())?);
                // The query measures for one second (`adxl345.py` l.172).
                self.setup.wait_seconds += 1.0;
                Ok(())
            }
            SetupCommand::MeasureAxesNoise { line, measurement_time } => {
                self.require_resonance_tester("MEASURE_AXES_NOISE")?;
                let seconds = match measurement_time {
                    Some(text) => float_param(&line, "MEAS_TIME", &text, Bound::Above(0.0))?,
                    None => resonances::DEFAULT_MEASUREMENT_SECONDS,
                };
                self.responses.push(resonances::axes_noise());
                self.setup.wait_seconds += seconds;
                Ok(())
            }
            SetupCommand::ShaperCalibrate { line, axis, chips, max_smoothing, name } => {
                self.require_resonance_tester("SHAPER_CALIBRATE")?;
                let request = ShaperRequest {
                    line: &line,
                    axis: axis.as_deref(),
                    chips: chips.as_deref(),
                    max_smoothing: max_smoothing.as_deref(),
                    name: name.as_deref(),
                };
                let unix_seconds = crate::backend::unix_time() as u64;
                let outcome = resonances::shaper_calibrate(
                    &request,
                    self.homed,
                    self.position,
                    &resonances::default_name_suffix(unix_seconds),
                )?;
                self.responses.extend(outcome.console);
                if !outcome.pending.is_empty() {
                    self.calibration.set_pending("input_shaper", outcome.pending);
                }
                if let Some([x, y, z]) = outcome.moved_to {
                    self.position[..3].copy_from_slice(&[x, y, z]);
                }
                self.setup.wait_seconds += outcome.wait_seconds;
                Ok(())
            }
            SetupCommand::GetPosition => {
                self.responses.push(self.position_message());
                Ok(())
            }
            SetupCommand::BltouchDebug { command } => {
                self.require(self.profile.bltouch, "BLTOUCH_DEBUG")?;
                self.responses.push(bltouch::debug(command.as_deref()));
                self.setup.wait_seconds += bltouch::PIN_MOVE_SECONDS;
                Ok(())
            }
            SetupCommand::BltouchStore { mode } => {
                self.require(self.profile.bltouch, "BLTOUCH_STORE")?;
                self.responses.push(bltouch::store(mode.as_deref()));
                Ok(())
            }
            SetupCommand::BedTiltCalibrate => self.bed_tilt_calibrate(),
            SetupCommand::EndstopPhaseCalibrate { stepper } => {
                self.require(self.profile.endstop_phase, "ENDSTOP_PHASE_CALIBRATE")?;
                let result = self.setup.endstop_phase.calibrate(stepper.as_deref())?;
                self.responses.extend(result.console);
                if let Some(options) = result.pending {
                    self.calibration.replace_pending(endstop_phase::SECTION, options);
                }
                Ok(())
            }
            SetupCommand::LoadCellTare { load_cell } => {
                self.load_cell_reply("LOAD_CELL_TARE", load_cell.as_deref(), |cell| Ok(cell.tare()))
            }
            SetupCommand::LoadCellCalibrate { load_cell } => {
                self.load_cell_reply("LOAD_CELL_CALIBRATE", load_cell.as_deref(), LoadCell::start_calibration)
            }
            SetupCommand::LoadCellRead { load_cell } => {
                self.load_cell_reply("LOAD_CELL_READ", load_cell.as_deref(), |cell| Ok(cell.read()))
            }
            SetupCommand::LoadCellDiagnostic { load_cell } => {
                self.load_cell_reply("LOAD_CELL_DIAGNOSTIC", load_cell.as_deref(), |cell| Ok(cell.diagnostic()))
            }
            SetupCommand::LoadCellTestTap { line, taps, timeout } => {
                self.require(self.profile.load_cell, "LOAD_CELL_TEST_TAP")?;
                let reply = LoadCell::test_tap(&line, taps.as_deref(), timeout.as_deref())?;
                self.take_reply(reply);
                Ok(())
            }
            SetupCommand::GuidedTare => {
                let reply = self.guided("TARE", LoadCell::guided_tare)?;
                self.take_reply(reply);
                Ok(())
            }
            SetupCommand::GuidedCalibrate { line, grams } => {
                let cell = self.setup.load_cell.as_mut().filter(|cell| cell.is_calibrating());
                let reply = cell
                    .and_then(|cell| cell.guided_calibrate(&line, grams.as_deref()))
                    .ok_or_else(|| unknown_command("CALIBRATE"))??;
                self.take_reply(reply);
                Ok(())
            }
        }
    }

    /// `ACCEPT` and `ABORT` belong to the load cell tool while it runs (`load_cell.py` l.173-181); `None` when they
    /// do not, so the manual probe may have them.
    pub(super) fn apply_load_cell_tool(&mut self, command: &CalibrationCommand) -> Option<Result<(), CommandError>> {
        let cell = self.setup.load_cell.as_mut().filter(|cell| cell.is_calibrating())?;
        let reply = match command {
            CalibrationCommand::Accept => cell.accept()?,
            CalibrationCommand::Abort => Ok(cell.abort()?),
            _ => return None,
        };
        Some(reply.map(|reply| self.take_reply(reply)))
    }

    /// `[load_cell_probe]` is registered as a mux command over `LOAD_CELL` that also answers without the key
    /// (`load_cell.py` l.59-84); every other value is the mux error.
    fn load_cell_reply(
        &mut self,
        command: &str,
        load_cell: Option<&str>,
        run: impl FnOnce(&mut LoadCell) -> Result<Reply, CommandError>,
    ) -> Result<(), CommandError> {
        let cell = self.setup.load_cell.as_mut().ok_or_else(|| unknown_command(command))?;
        if let Some(name) = load_cell.filter(|name| *name != load_cell::SECTION) {
            return Err(mux_error(name, "LOAD_CELL", &[load_cell::SECTION.to_owned()]));
        }
        let reply = run(cell)?;
        self.take_reply(reply);
        Ok(())
    }

    /// A command of the load cell tool: unknown while the tool does not run.
    fn guided(
        &mut self,
        command: &str,
        run: impl FnOnce(&mut LoadCell) -> Option<Reply>,
    ) -> Result<Reply, CommandError> {
        self.setup.load_cell.as_mut().and_then(run).ok_or_else(|| unknown_command(command))
    }

    fn take_reply(&mut self, reply: Reply) {
        self.responses.extend(reply.console);
        self.setup.wait_seconds += reply.wait_seconds;
        if let Some(options) = reply.pending {
            self.calibration.set_pending(load_cell::SECTION, options);
        }
    }

    fn require(&self, present: bool, command: &str) -> Result<(), CommandError> {
        if present { Ok(()) } else { Err(unknown_command(command)) }
    }

    fn bed_tilt_calibrate(&mut self) -> Result<(), CommandError> {
        self.require(self.profile.bed_tilt, "BED_TILT_CALIBRATE")?;
        let kind = self.probe_kind("BED_TILT_CALIBRATE")?;
        let outcome = bed_tilt::calibrate(self.homed, self.position, kind.offsets())?;
        self.responses.extend(outcome.console);
        self.calibration.set_pending(bed_tilt::SECTION, outcome.pending);
        self.position[..3].copy_from_slice(&outcome.moved_to);
        self.setup.wait_seconds += outcome.wait_seconds;
        Ok(())
    }

    /// `GET_POSITION` (`gcode_move.py` l.263-291): seven lines in one message. The toolhead and G-code lines are the
    /// fake's position (the G-code position of Klipper is the toolhead's, its base and homing origin are the `Z`
    /// offset). The stepper lines are derived from the kinematics and assumed step distances (`STEP_DISTANCE_*`).
    fn position_message(&self) -> String {
        let [x, y, z, e] = self.position;
        let mut steppers = vec![("stepper_x", x), ("stepper_y", y), ("stepper_z", z)];
        if self.profile.cartesian {
            // `cartesian.py`: each axis has its stepper.
        } else {
            // `corexy.py`: the two motors carry x + y and x - y.
            steppers[0].1 = x + y;
            steppers[1].1 = x - y;
        }
        if self.profile.quad_gantry_level {
            steppers.extend(["stepper_z1", "stepper_z2", "stepper_z3"].map(|name| (name, z)));
        }
        let step_distance = |name: &str| if name.starts_with("stepper_z") { STEP_DISTANCE_Z } else { STEP_DISTANCE_XY };
        let mcu: Vec<String> = steppers
            .iter()
            .map(|(name, value)| format!("{name}:{}", (value / step_distance(name)).round() as i64))
            .collect();
        let commanded: Vec<String> = steppers.iter().map(|(name, value)| format!("{name}:{value:.6}")).collect();
        let axes = |values: [f64; 4], letters: &str| {
            letters
                .chars()
                .zip(values)
                .map(|(letter, value)| format!("{letter}:{value:.6}"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let origin = self.z_offset;
        format!(
            "// mcu: {}\n// stepper: {}\n// kinematic: {}\n// toolhead: {}\n// gcode: {}\n// gcode base: {}\n// gcode homing: {}",
            mcu.join(" "),
            commanded.join(" "),
            axes([x, y, z, 0.0], "XYZ"),
            axes([x, y, z, e], "XYZE"),
            axes([x, y, z, e], "XYZE"),
            axes([0.0, 0.0, origin, 0.0], "XYZE"),
            axes([0.0, 0.0, origin, 0.0], "XYZ"),
        )
    }

    /// How long the answer of the script waits in real time for what the setup commands did.
    pub fn take_setup_wait(&mut self) -> Duration {
        let seconds = std::mem::take(&mut self.setup.wait_seconds);
        Duration::from_secs_f64(seconds / self.time_scale)
    }

    /// `SET_EXTRUDER_ROTATION_DISTANCE`: a mux command over the extruder steppers with the key `EXTRUDER` and no
    /// default (`extruder.py` l.35-37; `gcode.py` l.317-336 checks the key before the command runs). An extruder
    /// stepper registers under the last word of its section name (`extruder.py` l.12), so AFC's `AFC_stepper <lane>`
    /// answers as `<lane>` (`AFC_stepper.py` L121 at 790e74d).
    fn set_rotation_distance(
        &mut self,
        line: &str,
        extruder: Option<&str>,
        distance: Option<&str>,
    ) -> Result<(), CommandError> {
        let lanes = self.afc.iter().flat_map(Afc::extruder_steppers).map(|(lane, _)| lane.to_owned());
        let names: Vec<String> = self.extruder_names().into_iter().chain(lanes).collect();
        let extruder = extruder.ok_or_else(|| CommandError::new(format!("Error on '{line}': missing EXTRUDER")))?;
        if !names.iter().any(|name| name == extruder) {
            return Err(mux_error(extruder, "EXTRUDER", &names));
        }
        let distance = distance.map(|text| float_param(line, "DISTANCE", text, Bound::None)).transpose()?;
        let answer = self.setup.rotation_distances.apply(extruder, distance)?;
        self.responses.push(answer);
        Ok(())
    }

    /// `FORCE_MOVE` (`force_move.py` l.108-116): a mux command over every stepper, registered only with
    /// `enable_force_move` (l.42, l.56-59). It checks no temperature, takes distance / velocity seconds (l.15-31; the fake
    /// leaves out the acceleration ramps) and moves nothing the status reports. Without the option the command is
    /// unknown, which Klipper only says in the console while the script ends well (`gcode.py` l.283, l.316).
    fn force_move(
        &mut self,
        line: &str,
        stepper: Option<&str>,
        [distance, velocity, accel]: [Option<String>; 3],
    ) -> Result<(), CommandError> {
        if !self.profile.force_move {
            self.responses.push("// Unknown command:\"FORCE_MOVE\"".to_owned());
            return Ok(());
        }
        let lanes = self.afc.iter().flat_map(Afc::extruder_steppers).map(|(lane, _)| format!("AFC_stepper {lane}"));
        let names: Vec<String> = self.stepper_names().into_iter().chain(lanes).collect();
        let missing = |name: &str| CommandError::new(format!("Error on '{line}': missing {name}"));
        let stepper = stepper.ok_or_else(|| missing("STEPPER"))?;
        if !names.iter().any(|name| name == stepper) {
            return Err(mux_error(stepper, "STEPPER", &names));
        }
        let distance = distance.ok_or_else(|| missing("DISTANCE"))?;
        let distance = float_param(line, "DISTANCE", &distance, Bound::None)?;
        let velocity = velocity.ok_or_else(|| missing("VELOCITY"))?;
        let velocity = float_param(line, "VELOCITY", &velocity, Bound::Above(0.0))?;
        if let Some(accel) = accel {
            float_param(line, "ACCEL", &accel, Bound::Min(0.0))?;
        }
        self.setup.wait_seconds += distance.abs() / velocity;
        Ok(())
    }

    /// The steppers of the profile: its rails and extruders (`stepper_enable.py` l.85-89, `force_move.py` l.51-55).
    fn stepper_names(&self) -> Vec<String> {
        let rails = crate::rails::names(self.profile.quad_gantry_level).into_iter().map(str::to_owned);
        rails.chain(self.extruder_names()).collect()
    }

    fn extruder_names(&self) -> Vec<String> {
        let tools = self.toolchanger.iter().flat_map(|toolchanger| toolchanger.extra_extruders().map(|(name, _)| name));
        ["extruder".to_owned()].into_iter().chain(tools).collect()
    }

    fn probe_kind(&self, command: &str) -> Result<ProbeKind, CommandError> {
        if let Some(cell) = &self.setup.load_cell {
            return self
                .calibration
                .probe_kind()
                .map(|_| ProbeKind::LoadCell { calibrated: cell.is_calibrated() })
                .ok_or_else(|| unknown_command(command));
        }
        self.calibration.probe_kind().ok_or_else(|| unknown_command(command))
    }

    /// The probe's `z_offset` (`manual_probe.py` l.18-22): only the switch probe (`[probe]`, `[bltouch]`) has one.
    fn trigger_z_offset(&self, kind: ProbeKind) -> f64 {
        match kind {
            ProbeKind::Switch { .. } => self.calibration.switch_probe_z_offset(),
            ProbeKind::Eddy { .. } | ProbeKind::LoadCell { .. } => 0.0,
        }
    }

    fn require_resonance_tester(&self, command: &str) -> Result<(), CommandError> {
        if self.profile.resonance_tester { Ok(()) } else { Err(unknown_command(command)) }
    }

    fn probe_accuracy(&mut self, line: &str, samples: Option<&str>) -> Result<(), CommandError> {
        let kind = self.probe_kind("PROBE_ACCURACY")?;
        let samples = match samples {
            Some(text) => int_param(line, "SAMPLES", text, 1)?,
            None => hardware_check::DEFAULT_SAMPLES,
        };
        let mut console = Vec::new();
        let result = hardware_check::probe_accuracy(kind, samples, self.homed, self.position, &mut console);
        self.responses.extend(console);
        let run = result?;
        self.setup.wait_seconds += run.seconds;
        self.setup.probe_accuracy_samples = run.samples;
        self.position[2] = hardware_check::probe_accuracy_end_z(samples, self.trigger_z_offset(kind));
        Ok(())
    }

    /// `query_endstops` (listed because Klipper gives it a `get_status`).
    pub(super) fn add_setup_status(&self, objects: &mut Map<String, Value>) {
        let virtual_z = self.profile.probe_homes_z();
        objects.insert(
            "query_endstops".to_owned(),
            hardware_check::endstops_status(self.setup.endstops_queried, virtual_z),
        );
        // `probe.get_status` (`probe.py` l.70-75); the calibration builds the object with the initial values.
        if let Some(Value::Object(probe)) = objects.get_mut("probe") {
            probe.insert("last_query".to_owned(), json!(self.setup.probe_last_query));
            probe.insert("last_probe_position".to_owned(), json!(self.setup.probe_last_position));
            // `probe_accuracy.get_status` (pa l.17-18), loaded by every probe (`probe.py` l.62).
            objects.insert("probe_accuracy".to_owned(), json!({ "samples": self.setup.probe_accuracy_samples }));
        }
        if self.profile.endstop_phase {
            objects.insert("endstop_phase".to_owned(), self.setup.endstop_phase.status());
        }
        if self.setup.load_cell.is_some() {
            objects.insert("gcode".to_owned(), self.gcode_status());
        }
        // The load cell probe is one object: the probe's status with the cell's and the last tap's (`lp l.719-724`).
        if let (Some(cell), Some(Value::Object(probe))) = (&self.setup.load_cell, objects.get_mut("probe")) {
            probe.extend(cell.status());
        }
        // Klipper lists it under its section too, as every loaded object with a status (`klippy.py` l.112,
        // `webhooks.py` l.483-486); the core finds the load cell by it before subscribing.
        if self.setup.load_cell.is_some()
            && let Some(probe) = objects.get("probe").cloned()
        {
            objects.insert("load_cell_probe".to_owned(), probe);
        }
    }

    /// The `gcode` object (`klippy/gcode.py` l.176-183): `commands` maps each command the dispatcher has to `{}` or, with a help
    /// text, `{ "help": ... }`. Published only where Sailhand reads it (a printer with a load cell, whose
    /// `TARE`/`CALIBRATE`/`ACCEPT`/`ABORT` exist only while `LOAD_CELL_CALIBRATE` waits, `load_cell.py` l.173-195). Klipper lists
    /// every command; the fake lists the ones `printer.gcode.help` gets from the printer (`eddy_commands`), the same
    /// source, so both agree on the mode.
    fn gcode_status(&self) -> Value {
        let commands: Map<String, Value> =
            self.eddy_commands().into_iter().map(|(name, help)| (name.to_owned(), json!({ "help": help }))).collect();
        json!({ "commands": commands })
    }

    /// `[resonance_tester]` and `[adxl345]`, only on a machine that has them.
    pub(super) fn setup_config_sections(&self) -> Map<String, Value> {
        let mut sections = Map::new();
        // Frank's Voron sets this for the first setup of the Eddy probe (`docs/Eddy_Probe.md` l.377-379); without it
        // neither `FORCE_MOVE` nor `SET_KINEMATIC_POSITION` exist (force_move.py l.42-47, l.56-59).
        if self.profile.force_move {
            sections.insert("force_move".to_owned(), json!({ "enable_force_move": true }));
        }
        if self.profile.resonance_tester {
            sections.extend(resonances::config_sections());
        }
        if self.profile.bed_tilt {
            sections.insert(bed_tilt::SECTION.to_owned(), bed_tilt::settings());
        }
        if self.profile.endstop_phase {
            sections.extend(endstop_phase::config_sections());
        }
        if let Some(cell) = &self.setup.load_cell {
            sections.insert(load_cell::SECTION.to_owned(), Value::Object(cell.settings()));
        }
        sections
    }

    /// The commands the setup helpers register, with Klipper's help text (`printer.gcode.help`).
    pub(super) fn setup_help_commands(&self) -> Vec<(&'static str, &'static str)> {
        let mut commands = vec![
            ("SET_EXTRUDER_ROTATION_DISTANCE", "Set extruder rotation distance"), // extruder.py l.110
        ];
        if self.profile.force_move {
            commands.push(("FORCE_MOVE", "Manually move a stepper; invalidates kinematics")); // force_move l.107
            commands.push(("SET_KINEMATIC_POSITION", "Force a low-level kinematic position")); // force_move l.117
        }
        if self.profile.bltouch {
            commands.push(("BLTOUCH_DEBUG", "Send a command to the bltouch for debugging")); // bl l.258
            commands.push(("BLTOUCH_STORE", "Store an output mode in the BLTouch EEPROM")); // bl l.269
        }
        if self.profile.bed_tilt {
            commands.push(("BED_TILT_CALIBRATE", "Bed tilt calibration script")); // bt l.54
        }
        if self.profile.endstop_phase {
            commands.push(("ENDSTOP_PHASE_CALIBRATE", "Calibrate stepper phase")); // ep l.170
        }
        if let Some(cell) = &self.setup.load_cell {
            commands.extend(load_cell::help_commands(cell.is_calibrating()));
        }
        commands
    }
}
