//! Simulated printer: heaters, toolhead and print job.

use crate::afc::Afc;
use crate::calibration::{Calibration, CalibrationCommand, ExcludeObjects, ProbeVariant};
use crate::devices::{DeviceInputs, Devices};
use crate::files::GcodeFile;
use crate::gcode::{
    AfcCommand, Axis, Command, CommandError, DeviceCommand, MmuCommand, Move, RetractionChange, VelocityLimit,
};
use crate::gcode_text::{PrintText, Spot};
use crate::happy_hare::HappyHare;
use crate::history::{Sample, TemperatureStore};
use crate::layer_pause::LayerPause;
use crate::machine::{FILAMENT_SENSORS, MachineProfile, RUNOUT_SENSOR};
use crate::numbers::round;
use crate::pid_tuning::{self, PidConfig, PidRun};
use crate::print_objects::{self, Definitions};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::time::Duration;

mod afc;
mod config;
#[cfg(test)]
mod rotation_tests;
mod setup;
mod status;
#[cfg(test)]
mod tests;
mod toolchanger;
#[cfg(test)]
mod units_tests;
pub(crate) use toolchanger::mux_error;

const AMBIENT_TEMPERATURE: f64 = 24.0;
const HEAT_RATE_PER_SECOND: f64 = 3.0;
/// Klipper's feed rate before the first `F` in mm/s (`gcode_move.py` l.34).
const DEFAULT_FEED_RATE: f64 = 25.0;
const COOL_RATE_PER_SECOND: f64 = 0.5;
const MIN_EXTRUDE_TEMPERATURE: f64 = 170.0;
const MAX_EXTRUDER_TARGET: f64 = 300.0;
const MAX_BED_TARGET: f64 = 120.0;
const MIN_HEATER_TEMPERATURE: f64 = 10.0;
const MAX_CHAMBER_TARGET: f64 = 70.0;
/// Frank's Voron: `temp_coeff` of `[z_thermal_adjust]` and the `REF_TEMP` its start macro sets after the probing.
const Z_THERMAL_TEMP_COEFF: f64 = -0.000315;
const Z_THERMAL_REF_TEMP: f64 = 150.0;
const HOST_TEMPERATURE: f64 = 45.0;
const MAX_HOST_TEMPERATURE: f64 = 100.0;
/// A warm MCU (85 of 0..105 °C): the temperature scale of the UI shows it yellow (assumption, not from a real printer).
const MCU_TEMPERATURE: f64 = 85.0;
const MCU_TEMPERATURE_SWING: f64 = 0.4;
const MAX_MCU_TEMPERATURE: f64 = 105.0;
/// How far below and above its current value a sensor has been since Klipper started (`measured_min_temp`,
/// `measured_max_temp`); about the spread of a Voron's host and toolhead board (2026-11-15: CM4 36.0–44.3 °C at
/// 40.4 °C, EBB 60.5–87.7 °C at 87.4 °C).
const SENSOR_MEASURED_BELOW: f64 = 6.0;
const SENSOR_MEASURED_ABOVE: f64 = 3.0;
/// Klipper's default `min_temp` of a `temperature_sensor` (`extras/temperature_sensor.py`: `KELVIN_TO_CELSIUS`).
const MIN_SENSOR_TEMPERATURE: f64 = -273.15;
/// The host temperature wanders this much around `HOST_TEMPERATURE`, like a real CPU under changing load. Klipper
/// only reports changed values; this way status updates keep coming as on a real printer, whose readings never stand
/// still.
const HOST_TEMPERATURE_SWING: f64 = 0.4;
/// Macros every simulated printer knows; `_` macros are helper macros and invisible to the UI.
const MACROS: [&str; 13] = [
    "PRINT_START",
    "PRINT_END",
    "LOAD_FILAMENT",
    "UNLOAD_FILAMENT",
    "PARK",
    "_PURGE_HELPER",
    "PAUSE",
    LAYER_PAUSE_NEXT_MACRO,
    LAYER_PAUSE_AT_MACRO,
    PRINT_STATS_INFO_MACRO,
    crate::gcode::DEMO_BED_CLEAR_PROMPT,
    crate::gcode::DEMO_BUTTONS_PROMPT,
    crate::gcode::DEMO_HEAT_SOAK,
];
/// Mainsail's layer pause macros (mainsail-config), see [`LayerPause`].
const LAYER_PAUSE_NEXT_MACRO: &str = "SET_PAUSE_NEXT_LAYER";
const LAYER_PAUSE_AT_MACRO: &str = "SET_PAUSE_AT_LAYER";
const PRINT_STATS_INFO_MACRO: &str = "SET_PRINT_STATS_INFO";
/// Templates of the macros above, so parameters and defaults can be read like on a real printer.
const MACRO_TEMPLATES: [(&str, &str); 13] = [
    ("PRINT_START", "{% set BED = params.BED|default(60) %}\nM140 S{BED}\nM109 S{params.EXTRUDER|default(210)}"),
    ("PRINT_END", "M104 S0\nM140 S0"),
    ("LOAD_FILAMENT", "{% set TEMP = params.TEMP|default(230)|float %}\nM104 S{TEMP}"),
    ("UNLOAD_FILAMENT", "{% if 'SKIP_HEAT' not in params %}M104 S{params.TEMP|default(230)}{% endif %}"),
    ("PARK", "{% set Z = params.Z|default(10) %}\nG91\nG1 Z{Z}\nG90"),
    ("_PURGE_HELPER", "G1 E{params.AMOUNT|default(5)}"),
    ("PAUSE", "PAUSE_BASE"),
    (
        LAYER_PAUSE_NEXT_MACRO,
        "{% set ENABLE = params.ENABLE|default(1)|int != 0 %}\n{% set MACRO = params.MACRO|default('PAUSE') %}",
    ),
    (
        LAYER_PAUSE_AT_MACRO,
        "{% set ENABLE = params.ENABLE|int != 0 if params.ENABLE is defined else params.LAYER is defined %}\n{% set LAYER = params.LAYER|default(0)|int %}\n{% set MACRO = params.MACRO|default('PAUSE') %}",
    ),
    (PRINT_STATS_INFO_MACRO, "SET_PRINT_STATS_INFO_BASE {rawparams}"),
    // Demos for the client's macro prompt dialog (not from a real printer): the example of the issue and one with
    // buttons and a button group. Each sends `RESPOND TYPE=command MSG="action:prompt_..."` lines.
    (
        crate::gcode::DEMO_BED_CLEAR_PROMPT,
        "RESPOND TYPE=command MSG=\"action:prompt_begin Is the bed empty?\"\nRESPOND TYPE=command MSG=\"action:prompt_show\"",
    ),
    (
        crate::gcode::DEMO_BUTTONS_PROMPT,
        "RESPOND TYPE=command MSG=\"action:prompt_begin Filament runout\"\nRESPOND TYPE=command MSG=\"action:prompt_show\"",
    ),
    (crate::gcode::DEMO_HEAT_SOAK, crate::gcode::DEMO_HEAT_SOAK_BODY),
];
/// The macro that replaces the Klipper command of the same name, and the name the original keeps (`rename_existing`).
pub(crate) const BED_MESH_MACRO: (&str, &str) = ("BED_MESH_CALIBRATE", "_BED_MESH_CALIBRATE");
/// Klipper's message after a move outside the axis limits, for `FAKE_PRINT_ERROR`.
const PRINT_ERROR_MESSAGE: &str = "Move out of range: 310.000 150.000 12.400 [482.120]";
const AXIS_MINIMUM: [f64; 4] = [0.0; 4];
const AXIS_MAXIMUM: [f64; 4] = [300.0, 300.0, 300.0, 0.0];
const ALL_AXES: [Axis; 3] = [Axis::X, Axis::Y, Axis::Z];
const EXTRUDER_INDEX: usize = 3;
/// `[virtual_sdcard] path` of the simulated host, assumed.
const GCODES_DIRECTORY: &str = "/home/pi/printer_data/gcodes";
const SHUTDOWN_MESSAGE: &str = "Shutdown due to M112 command";
/// Klipper's default `[idle_timeout] timeout`; afterwards heaters and motors are switched off.
const IDLE_TIMEOUT_SECONDS: f64 = 600.0;
/// How long `idle_timeout` reports "Printing" (busy) after a command.
const BUSY_SECONDS: f64 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KlippyState {
    Ready,
    Shutdown,
}

impl KlippyState {
    fn as_str(self) -> &'static str {
        match self {
            KlippyState::Ready => "ready",
            KlippyState::Shutdown => "shutdown",
        }
    }

    fn message(self) -> &'static str {
        match self {
            KlippyState::Ready => "Printer is ready",
            KlippyState::Shutdown => SHUTDOWN_MESSAGE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintState {
    Standby,
    Printing,
    Paused,
    Complete,
    Cancelled,
    Error,
}

impl PrintState {
    pub fn as_str(self) -> &'static str {
        match self {
            PrintState::Standby => "standby",
            PrintState::Printing => "printing",
            PrintState::Paused => "paused",
            PrintState::Complete => "complete",
            PrintState::Cancelled => "cancelled",
            PrintState::Error => "error",
        }
    }

    pub fn is_active(self) -> bool {
        matches!(self, PrintState::Printing | PrintState::Paused)
    }
}

#[derive(Debug, Clone, Copy)]
struct Heater {
    temperature: f64,
    target: f64,
    /// Set by `FAKE_OVERSHOOT`: the reading lies this far above the simulated temperature until the target changes.
    overshoot: f64,
}

impl Heater {
    fn cold() -> Self {
        Self { temperature: AMBIENT_TEMPERATURE, target: 0.0, overshoot: 0.0 }
    }

    fn advance(&mut self, seconds: f64) {
        let goal = self.target.max(AMBIENT_TEMPERATURE);
        let rate = if self.temperature < goal { HEAT_RATE_PER_SECOND } else { COOL_RATE_PER_SECOND };
        self.temperature = step_towards(self.temperature, goal, rate * seconds);
    }

    fn set_target(&mut self, target: f64, maximum: f64) -> Result<(), CommandError> {
        // Like Klipper: 0 switches off, everything else must lie within min_temp..=max_temp.
        if target != 0.0 && !(MIN_HEATER_TEMPERATURE..=maximum).contains(&target) {
            return Err(CommandError::new(format!(
                "Requested temperature ({target:.1}) out of range ({MIN_HEATER_TEMPERATURE:.1}:{maximum:.1})"
            )));
        }
        self.target = target;
        self.overshoot = 0.0;
        Ok(())
    }

    /// The temperature Klipper would report.
    fn reading(&self) -> f64 {
        self.temperature + self.overshoot
    }

    fn to_json(self) -> Value {
        json!({ "temperature": round(self.reading(), 2), "target": self.target })
    }
}

#[derive(Debug, Clone)]
struct PrintJob {
    estimated_time: f64,
    layer_count: u32,
    filament_total: f64,
    /// Klipper keeps the objects of the last file until the next one starts.
    object_definitions: Definitions,
    text: &'static PrintText,
    /// The top of each layer in mm.
    layer_tops: Vec<f64>,
}

/// `[printer]` limits, changed by `SET_VELOCITY_LIMIT` until the next restart.
#[derive(Debug, Clone, Copy)]
struct Limits {
    max_velocity: f64,
    max_accel: f64,
    square_corner_velocity: f64,
    minimum_cruise_ratio: f64,
}

const CONFIGURED_LIMITS: Limits =
    Limits { max_velocity: 300.0, max_accel: 3000.0, square_corner_velocity: 5.0, minimum_cruise_ratio: 0.5 };
const CONFIGURED_PRESSURE_ADVANCE: f64 = 0.04;
const CONFIGURED_SMOOTH_TIME: f64 = 0.04;

/// `[firmware_retraction]`, changed by `SET_RETRACTION`.
#[derive(Debug, Clone, Copy)]
struct Retraction {
    retract_length: f64,
    retract_speed: f64,
    unretract_extra_length: f64,
    unretract_speed: f64,
}

const CONFIGURED_RETRACTION: Retraction =
    Retraction { retract_length: 0.5, retract_speed: 35.0, unretract_extra_length: 0.0, unretract_speed: 30.0 };

#[derive(Debug, Clone)]
pub struct Printer {
    time_scale: f64,
    /// Simulated seconds since the start.
    uptime: f64,
    /// Klipper's reactor time: real seconds since the start, the `eventtime` of the status; a restart keeps it, as the
    /// host's monotonic clock runs on.
    reactor_time: f64,
    profile: MachineProfile,
    mmu: Option<HappyHare>,
    /// `None` without AFC.
    afc: Option<Afc>,
    /// `None` without a tool changer; the heaters of its extra extruders live in there.
    toolchanger: Option<toolchanger::Toolchanger>,
    klippy: KlippyState,
    extruder: Heater,
    bed: Heater,
    chamber: Option<Heater>,
    position: [f64; 4],
    /// Where the print has the nozzle on the bed; `None` without a print and once the toolhead is moved otherwise.
    nozzle: Option<[f64; 2]>,
    homed: [bool; 3],
    relative_positioning: bool,
    relative_extrusion: bool,
    /// The feed rate of the last `F` in mm/s.
    feed_rate: f64,
    /// Simulated seconds the queued extrusions still run; `M400` waits for them.
    extruding_seconds: f64,
    /// Positioning modes and feed rate (relative positioning, relative extrusion, mm/s) by the name of
    /// `SAVE_GCODE_STATE`.
    saved_gcode_states: HashMap<String, (bool, bool, f64)>,
    fan_speed: f64,
    speed_factor: f64,
    extrude_factor: f64,
    pressure_advance: f64,
    smooth_time: f64,
    limits: Limits,
    /// `None` without the module (profile `basic`).
    retraction: Option<Retraction>,
    /// Fans, LEDs and sensors beyond the basics; `None` in the profile `basic`.
    devices: Option<Devices>,
    temperatures: TemperatureStore,
    z_offset: f64,
    calibration: Calibration,
    /// The PID values of printer.cfg and the tuning that runs, if one does.
    pid_config: PidConfig,
    pid_run: Option<PidRun>,
    /// Rotation distances, the endstop query and the waiting of the setup helpers' commands.
    setup: setup::SetupState,
    gantry_leveled: bool,
    print_state: PrintState,
    filename: String,
    message: String,
    /// `display_status.message`: set by `M117` and `SET_DISPLAY_TEXT`, kept across prints.
    display_message: Option<String>,
    /// Console lines of `RESPOND` and the demo macros, not yet sent.
    responses: Vec<String>,
    print_duration: f64,
    total_duration: f64,
    job: Option<PrintJob>,
    excluded_objects: Vec<String>,
    /// The filament sensors (Klipper objects) switched off with `SET_FILAMENT_SENSOR`, whoever created them. A restart
    /// switches them on again, as for Klipper's own sensors; Happy Hare would keep its own off (not simulated).
    sensors_off: std::collections::BTreeSet<String>,
    layer_pause: LayerPause,
    /// Simulated seconds since the last command; drives `idle_timeout.state`.
    inactive_seconds: f64,
}

impl Printer {
    #[cfg(test)]
    pub fn new(time_scale: f64) -> Self {
        Self::with_profile(time_scale, MachineProfile::default())
    }

    /// The active spool changes the filament changers and the tool macros reported since the last call, oldest first:
    /// Happy Hare after a load and at the start of an unload, AFC after a load into and an unload from the toolhead,
    /// the macros of the tool changer on a tool change.
    pub fn take_active_spool_events(&mut self) -> Vec<Option<u32>> {
        let mut events = self.mmu.as_mut().map_or_default(HappyHare::take_active_spool_events);
        events.extend(self.afc.as_mut().map_or_default(Afc::take_active_spool_events));
        events.extend(self.toolchanger.as_mut().map_or_default(toolchanger::Toolchanger::take_active_spool_events));
        events
    }

    /// The console lines the plugins wrote since the last call (`RESPOND`, Happy Hare's and AFC's log messages).
    pub fn take_console(&mut self) -> Vec<String> {
        let mut lines = std::mem::take(&mut self.responses);
        lines.extend(self.calibration.take_console());
        lines.extend(self.mmu.as_mut().map_or_default(HappyHare::take_console));
        lines.extend(self.afc.as_mut().map_or_default(Afc::take_console));
        lines
    }

    /// What long calibrations write after their run, and how long that takes in real time.
    pub fn take_deferred(&mut self) -> (Vec<String>, Duration) {
        let mut deferred = self.mmu.as_mut().map_or_default(HappyHare::take_deferred);
        deferred.append(self.afc.as_mut().map_or_default(Afc::take_deferred));
        (deferred.lines, Duration::from_secs_f64(deferred.seconds / self.time_scale))
    }

    /// Whether the machine has a probe (`[probe]` or `[probe_eddy_current]`), so Klipper has `Z_OFFSET_APPLY_PROBE`.
    pub fn has_probe(&self) -> bool {
        self.calibration.has_probe()
    }

    /// Whether a filament changer tells Moonraker the active spool.
    /// The commands of the Eddy probe's and the setup helpers' modules (`printer.gcode.help`), each with Klipper's
    /// help text.
    pub fn eddy_commands(&self) -> Vec<(&'static str, &'static str)> {
        let mut commands = self.calibration.help_commands();
        commands.extend(self.setup_help_commands());
        commands
    }

    pub fn with_profile(time_scale: f64, profile: MachineProfile) -> Self {
        let afc = profile.afc.map(|layout| Afc::new(layout, profile.spoolman));
        let setup = setup::SetupState::new(&profile, afc.as_ref());
        let mut printer = Self {
            time_scale,
            uptime: 0.0,
            reactor_time: 0.0,
            profile,
            mmu: match (profile.mmu_units, profile.mmu_gates) {
                (Some(units), _) => Some(HappyHare::with_units(units, profile.spoolman_mode)),
                (None, gates) => gates.map(|gates| HappyHare::new(gates, profile.spoolman_mode)),
            }
            .map(|hare| hare.with_feedback(profile.buffer, profile.encoder)),
            toolchanger: if profile.tools > 0 {
                Some(toolchanger::Toolchanger::new(&profile))
            } else {
                afc.as_ref()
                    .filter(|afc| afc.is_toolchanger())
                    .map(|afc| toolchanger::Toolchanger::afc_heads(afc.head_count(), 0))
            },
            afc,
            klippy: KlippyState::Ready,
            extruder: Heater::cold(),
            bed: Heater::cold(),
            chamber: profile.chamber_heater.then(Heater::cold),
            position: [0.0; 4],
            nozzle: None,
            homed: [false; 3],
            relative_positioning: false,
            relative_extrusion: false,
            feed_rate: DEFAULT_FEED_RATE,
            extruding_seconds: 0.0,
            saved_gcode_states: HashMap::new(),
            fan_speed: 0.0,
            speed_factor: 1.0,
            extrude_factor: 1.0,
            pressure_advance: CONFIGURED_PRESSURE_ADVANCE,
            smooth_time: CONFIGURED_SMOOTH_TIME,
            limits: CONFIGURED_LIMITS,
            retraction: profile.devices.then_some(CONFIGURED_RETRACTION),
            devices: profile.devices.then(Devices::default),
            temperatures: TemperatureStore::default(),
            z_offset: 0.0,
            calibration: {
                let calibration = Calibration::new(profile.probe, profile.eddy, profile.bed_mesh, profile.bed_screws);
                let calibration = if profile.eddy_fresh { calibration.with_eddy_fresh() } else { calibration };
                let calibration = if profile.eddy_tap { calibration.with_eddy_tap() } else { calibration };
                let calibration =
                    if profile.axis_twist_compensation { calibration.with_axis_twist() } else { calibration };
                let calibration = match (profile.bltouch, profile.load_cell) {
                    (true, _) => calibration.with_probe_variant(ProbeVariant::BlTouch),
                    (_, true) => calibration.with_probe_variant(ProbeVariant::LoadCell),
                    _ => calibration,
                };
                let has_z_endstop = profile.bltouch || profile.eddy_z_endstop;
                let calibration = if has_z_endstop { calibration.with_z_endstop() } else { calibration };
                if profile.round_bed { calibration.with_round_mesh() } else { calibration }
            },
            pid_config: PidConfig::new(),
            pid_run: None,
            setup,
            gantry_leveled: false,
            print_state: PrintState::Standby,
            filename: String::new(),
            message: String::new(),
            display_message: None,
            responses: Vec::new(),
            print_duration: 0.0,
            total_duration: 0.0,
            job: None,
            excluded_objects: Vec::new(),
            sensors_off: std::collections::BTreeSet::new(),
            layer_pause: LayerPause::default(),
            inactive_seconds: BUSY_SECONDS,
        };
        printer.follow_afc_shuttle();
        printer
    }

    /// The file of a running or paused job; Moonraker does not delete it.
    pub fn is_printing(&self, path: &str) -> bool {
        self.print_state.is_active() && self.filename == path
    }

    pub fn print_state(&self) -> PrintState {
        self.print_state
    }

    /// The job as Moonraker's history records it when it ended; `None` while it runs or without a job. A shutdown
    /// ends a running job in the history although `print_stats` still shows it (Moonraker `components/history.py`,
    /// `_handle_shutdown`: `finish_job("klippy_shutdown", ...)` on `server:klippy_shutdown`).
    pub fn ended_job(&self, end_time: f64) -> Option<Value> {
        let status = match self.print_state {
            PrintState::Complete => "completed",
            PrintState::Cancelled => "cancelled",
            _ if self.klippy == KlippyState::Shutdown && !self.filename.is_empty() => "klippy_shutdown",
            PrintState::Error => "error",
            PrintState::Standby | PrintState::Printing | PrintState::Paused => return None,
        };
        Some(json!({
            "job_id": format!("{:06X}", end_time as u64),
            "filename": self.filename,
            "status": status,
            "start_time": end_time - self.total_duration,
            "end_time": end_time,
            "print_duration": round(self.print_duration, 2),
            "total_duration": round(self.total_duration, 2),
            "filament_used": round(self.filament_used(), 2),
            "exists": true,
        }))
    }

    pub fn advance(&mut self, elapsed: Duration) {
        let seconds = elapsed.as_secs_f64() * self.time_scale;
        self.reactor_time += elapsed.as_secs_f64();
        self.uptime += seconds;
        self.advance_pid_run(seconds);
        self.extruder.advance(seconds);
        if let Some(toolchanger) = self.toolchanger.as_mut() {
            toolchanger.advance(seconds);
        }
        if let Some(afc) = self.afc.as_mut() {
            afc.advance(seconds);
        }
        self.bed.advance(seconds);
        if let Some(chamber) = self.chamber.as_mut() {
            chamber.advance(seconds);
        }
        self.advance_print(seconds);
        self.extruding_seconds = (self.extruding_seconds - seconds).max(0.0);
        self.calibration.advance(seconds);
        self.advance_idle(seconds);
        self.follow_mmu_pause();
        let samples = self.temperature_samples();
        self.temperatures.advance(seconds, || samples.clone());
    }

    fn mcu_temperature(&self) -> f64 {
        MCU_TEMPERATURE + MCU_TEMPERATURE_SWING * (self.uptime / 11.0).sin()
    }

    fn host_temperature(&self) -> f64 {
        HOST_TEMPERATURE + HOST_TEMPERATURE_SWING * (self.uptime / 7.0).sin()
    }

    /// `server.temperature_store`.
    pub fn temperature_store(&self) -> Value {
        self.temperatures.to_json()
    }

    fn temperature_samples(&self) -> Vec<(String, Sample)> {
        let heater = |heater: &Heater| Sample {
            temperature: heater.reading(),
            heater: Some((heater.target, if heater.target > heater.reading() { 1.0 } else { 0.0 })),
        };
        let mut samples =
            vec![("extruder".to_owned(), heater(&self.extruder)), ("heater_bed".to_owned(), heater(&self.bed))];
        for (name, extruder) in self.toolchanger.iter().flat_map(toolchanger::Toolchanger::extra_extruders) {
            samples.push((name, heater(extruder)));
        }
        if let Some(chamber) = &self.chamber {
            samples.push(("heater_generic chamber".to_owned(), heater(chamber)));
        }
        if let Some(temperature) = self.calibration.drift_temperature() {
            samples.push((crate::eddy_drift::SECTION.to_owned(), Sample { temperature, heater: None }));
        }
        samples.push((
            "temperature_sensor raspberry_pi".to_owned(),
            Sample { temperature: self.host_temperature(), heater: None },
        ));
        samples
            .push(("temperature_sensor mcu".to_owned(), Sample { temperature: self.mcu_temperature(), heater: None }));
        samples
    }

    fn advance_idle(&mut self, seconds: f64) {
        if self.print_state == PrintState::Printing {
            self.inactive_seconds = 0.0;
            return;
        }
        let timeout = self.idle_timeout_seconds();
        let was_idle = self.inactive_seconds >= timeout;
        self.inactive_seconds += seconds;
        if !was_idle && self.inactive_seconds >= timeout {
            self.switch_heaters_off();
            self.homed = [false; 3];
        }
    }

    /// Klipper's idle timeout in simulated seconds: Happy Hare sets its `timeout_pause` while it holds a pause
    /// (`SET_IDLE_TIMEOUT`, `mmu_controller.py` v4.3.0 L2885, back to the default at L2950).
    fn idle_timeout_seconds(&self) -> f64 {
        if self.mmu.as_ref().is_some_and(HappyHare::holds_pause) {
            crate::happy_hare::TIMEOUT_PAUSE_SECONDS
        } else {
            IDLE_TIMEOUT_SECONDS
        }
    }

    /// Happy Hare's timers of an MMU pause; every pause of the fake is one. The heater of the paused extruder goes off
    /// when its timer fires (`_hotend_off_handler` does nothing while printing), and `idle_timeout_time` is when
    /// Klipper's idle timeout would end, only while it is `Ready` (`_idle_timeout_time`, `mmu_controller.py` v4.3.0
    /// L2274-2294: rounded to whole seconds).
    fn follow_mmu_pause(&mut self) {
        let paused = self.print_state == PrintState::Paused;
        if paused && self.mmu.as_ref().is_some_and(|mmu| !mmu.holds_pause()) {
            // `SET_IDLE_TIMEOUT` in `Ready` starts the timer anew (`idle_timeout.py` L113-115 at 9ef7a5b).
            self.inactive_seconds = self.inactive_seconds.min(BUSY_SECONDS);
        }
        let (now, time_scale) = (self.reactor_time, self.time_scale);
        let idle_timeout_time = (self.idle_state() == "Ready")
            .then(|| (now + (self.idle_timeout_seconds() - self.inactive_seconds) / time_scale).round());
        let Some(mmu) = self.mmu.as_mut() else { return };
        mmu.follow_pause(paused, now, time_scale);
        mmu.set_idle_timeout_time(idle_timeout_time);
        if mmu.take_heater_off(now) && self.print_state != PrintState::Printing {
            self.extruder.target = 0.0;
        }
    }

    fn idle_state(&self) -> &'static str {
        if self.print_state == PrintState::Printing || self.inactive_seconds < BUSY_SECONDS {
            "Printing"
        } else if self.inactive_seconds >= self.idle_timeout_seconds() {
            "Idle"
        } else {
            "Ready"
        }
    }

    /// Runs one command; a rejected command reaches the tool changer plugin as Klipper's `gcode:command_error` event.
    pub fn apply(&mut self, command: Command) -> Result<(), CommandError> {
        let result = self.apply_command(command);
        if result.is_err() {
            self.note_command_error();
        }
        self.follow_mmu_pause();
        result
    }

    fn apply_command(&mut self, command: Command) -> Result<(), CommandError> {
        self.ensure_running()?;
        self.inactive_seconds = 0.0;
        match command {
            Command::Home(axes) => {
                let homes_z = axes.is_empty() || axes.contains(&Axis::Z);
                if homes_z && self.profile.probe_homes_z() {
                    self.calibration.check_eddy_can_probe()?;
                }
                self.initialize_toolchanger_on_home()?;
                self.home(&axes)
            }
            Command::SetExtruderTarget { tool, target } => {
                self.extruder_of_tool_mut(tool)?.set_target(target, MAX_EXTRUDER_TARGET)?
            }
            Command::SetBedTarget(target) => self.bed.set_target(target, MAX_BED_TARGET)?,
            Command::SetFanSpeed(speed) => self.set_part_fan_speed(speed),
            Command::AbsolutePositioning => self.relative_positioning = false,
            Command::RelativePositioning => self.relative_positioning = true,
            Command::SaveGcodeState(name) => {
                let state = (self.relative_positioning, self.relative_extrusion, self.feed_rate);
                self.saved_gcode_states.insert(name, state);
            }
            Command::RestoreGcodeState(name) => {
                let Some(&(positioning, extrusion, feed_rate)) = self.saved_gcode_states.get(&name) else {
                    // Klipper's text (klippy/extras/gcode_move.py, cmd_RESTORE_GCODE_STATE).
                    return Err(CommandError::new(format!("Unknown g-code state: {name}")));
                };
                (self.relative_positioning, self.relative_extrusion) = (positioning, extrusion);
                self.feed_rate = feed_rate;
            }
            Command::Move(movement) => self.move_toolhead(movement)?,
            Command::WaitForMoves => self.setup.add_wait(std::mem::take(&mut self.extruding_seconds)),
            Command::SetKinematicPosition { x, y, z, set_homed, clear_homed } => {
                self.set_kinematic_position([x, y, z], &set_homed, &clear_homed)?
            }
            Command::DisableSteppers => self.homed = [false; 3],
            Command::SetGcodeOffset { z, z_adjust } => self.set_z_offset(z, z_adjust),
            Command::AbsoluteExtrusion => self.relative_extrusion = false,
            Command::RelativeExtrusion => self.relative_extrusion = true,
            Command::SetSpeedFactor(factor) => self.speed_factor = factor.max(0.01),
            Command::SetExtrudeFactor(factor) => self.extrude_factor = factor.max(0.01),
            Command::SetPressureAdvance { advance, smooth_time } => {
                self.pressure_advance = advance.unwrap_or(self.pressure_advance).max(0.0);
                self.smooth_time = smooth_time.unwrap_or(self.smooth_time).max(0.0);
            }
            Command::SetVelocityLimit(limit) => self.set_velocity_limit(limit),
            Command::SetRetraction(change) => self.set_retraction(change)?,
            Command::Device(command) => self.apply_device(command)?,
            Command::SetHeaterTemperature { heater, target } => self.set_named_heater(&heater, target)?,
            Command::FakeOvershoot { heater, delta } => self.named_heater_mut(&heater)?.0.overshoot = delta,
            Command::ExcludeObject { name } => self.exclude_object(&name),
            Command::SetFilamentSensor { sensor, enabled } => self.set_filament_sensor(&sensor, enabled)?,
            Command::PidCalibrate { heater, target } => self.start_pid_run(&heater, target)?,
            Command::SaveConfig => {
                self.pid_config.save(&self.calibration.pending_json());
                self.calibration.save();
            }
            Command::Calibration(CalibrationCommand::ZOffsetApplyProbe { tap }) => {
                let text = self.calibration.apply_z_offset(self.z_offset, tap)?;
                self.responses.push(text);
            }
            Command::Calibration(CalibrationCommand::ZOffsetApplyEndstop) => {
                let text = self.calibration.apply_z_offset_to_endstop(self.z_offset)?;
                self.responses.push(text);
            }
            Command::Calibration(command) => match self.apply_load_cell_tool(&command) {
                Some(result) => result?,
                None => {
                    let homed = self.homed.iter().all(|homed| *homed);
                    self.calibration.set_exclude_objects(self.exclude_objects_for_mesh());
                    self.calibration.apply(command, homed)?;
                }
            },
            Command::Setup(command) => self.apply_setup(command)?,
            Command::QuadGantryLevel => self.level_gantry()?,
            Command::Mmu(command) => self.apply_mmu(command)?,
            Command::Toolchanger(command) => self.apply_toolchanger(command)?,
            Command::Afc(command) => self.apply_afc(command)?,
            Command::LayerPause(command) => self.layer_pause.apply(command),
            Command::DisplayText(message) => self.display_message = message,
            Command::Respond(lines) => self.responses.extend(lines),
            Command::ResetPrintFile => self.reset_print_file(),
            Command::FakePrintError => self.fail_print()?,
            Command::FakePrintProgress { percent } => self.jump_print(percent)?,
            Command::FakeMmuPause { message, extra_button } => self.mmu_pause(message, extra_button)?,
            // The session delays the answer of a dwell; the printer itself does nothing.
            Command::Help | Command::Dwell(_) | Command::Ignored => {}
        }
        Ok(())
    }

    pub fn start_print(&mut self, file: &GcodeFile) -> Result<(), CommandError> {
        self.ensure_running()?;
        if self.print_state.is_active() {
            return Err(CommandError::new("Print job already in progress"));
        }
        self.extruder.target = file.first_layer_extruder_temperature;
        self.bed.target = file.first_layer_bed_temperature;
        self.filename = file.path.clone();
        self.message.clear();
        self.print_duration = 0.0;
        self.total_duration = 0.0;
        self.excluded_objects.clear();
        self.job = Some(PrintJob {
            estimated_time: file.estimated_time,
            layer_count: file.layer_count,
            filament_total: file.filament_total(),
            object_definitions: file.object_definitions(),
            text: file.print_text(),
            layer_tops: (1..=file.layer_count).map(|layer| file.layer_top(layer)).collect(),
        });
        self.print_state = PrintState::Printing;
        self.follow_file();
        Ok(())
    }

    pub fn pause_print(&mut self) -> Result<(), CommandError> {
        self.transition(PrintState::Printing, PrintState::Paused)
    }

    /// Happy Hare's pause after an MMU error: the print pauses and its dialog appears (`handle_mmu_error`).
    fn mmu_pause(&mut self, message: bool, extra_button: bool) -> Result<(), CommandError> {
        let Some(mmu) = &self.mmu else {
            return Err(CommandError::new("Unknown command:\"FAKE_MMU_PAUSE\""));
        };
        let notice = mmu.pause_notice(message, extra_button);
        self.pause_print()?;
        self.responses.extend(notice);
        Ok(())
    }

    pub fn resume_print(&mut self) -> Result<(), CommandError> {
        self.transition(PrintState::Paused, PrintState::Printing)
    }

    pub fn cancel_print(&mut self) -> Result<(), CommandError> {
        self.ensure_running()?;
        if !self.print_state.is_active() {
            return Err(CommandError::new("No active print job"));
        }
        self.print_state = PrintState::Cancelled;
        self.end_job();
        Ok(())
    }

    /// Klipper's `SDCARD_RESET_FILE` (`klippy/extras/virtual_sdcard.py`, `cmd_SDCARD_RESET_FILE` -> `_reset_file`):
    /// closes the file, stopping an active print first, and calls `print_stats.reset()` (`print_stats.py`): standby
    /// without file name, message, durations, filament and layers. `exclude_object` drops its objects on the event
    /// `virtual_sdcard:reset_file`. No G-code runs, so the heaters keep their targets. Not simulated: Moonraker's
    /// history records a print reset while active as cancelled (`history.py`, `_on_job_state_changed`).
    fn reset_print_file(&mut self) {
        self.print_state = PrintState::Standby;
        self.filename.clear();
        self.message.clear();
        self.print_duration = 0.0;
        self.total_duration = 0.0;
        self.job = None;
        self.excluded_objects.clear();
        self.nozzle = None;
    }

    fn fail_print(&mut self) -> Result<(), CommandError> {
        if !self.print_state.is_active() {
            return Err(CommandError::new("No active print job"));
        }
        self.print_state = PrintState::Error;
        self.message = PRINT_ERROR_MESSAGE.to_owned();
        self.end_job();
        Ok(())
    }

    /// A paused print jumps with its head parked, so it is on no line of the file.
    fn jump_print(&mut self, percent: usize) -> Result<(), CommandError> {
        let job = self.job.as_ref().filter(|_| self.print_state.is_active());
        let estimated_time = job.ok_or_else(|| CommandError::new("No active print job"))?.estimated_time;
        self.print_duration = estimated_time * percent.min(100) as f64 / 100.0;
        if percent >= 100 {
            self.print_state = PrintState::Complete;
            self.end_job();
        } else if self.print_state == PrintState::Printing {
            self.follow_file();
        } else {
            self.nozzle = None;
        }
        Ok(())
    }

    fn end_job(&mut self) {
        self.nozzle = None;
        self.switch_heaters_off();
        self.layer_pause.clear();
    }

    /// Like Klipper: `print_stats` has no shutdown handler, virtual_sdcard stops reading and notes a pause, so the
    /// lost print stays "paused" until the restart.
    pub fn emergency_stop(&mut self) {
        self.klippy = KlippyState::Shutdown;
        self.switch_heaters_off();
        if self.print_state == PrintState::Printing {
            self.print_state = PrintState::Paused;
        }
    }

    pub fn restart(&mut self) {
        let reactor_time = self.reactor_time;
        let before = std::mem::replace(self, Self::with_profile(self.time_scale, self.profile));
        // Happy Hare and AFC keep their calibration in files.
        if let (Some(mmu), Some(old)) = (self.mmu.as_mut(), &before.mmu) {
            mmu.keep_saved_values(old);
        }
        if let (Some(afc), Some(old)) = (self.afc.as_mut(), &before.afc) {
            afc.keep_saved_values(old);
        }
        self.reactor_time = reactor_time;
    }

    /// Klipper's reactor time in seconds, the `eventtime` of the status.
    pub fn eventtime(&self) -> f64 {
        self.reactor_time
    }
    /// Klipper text for the current state, as returned by `printer.info`.
    pub fn state_message(&self) -> &'static str {
        self.klippy.message()
    }

    pub fn klippy_state(&self) -> &'static str {
        self.klippy.as_str()
    }

    pub fn is_shut_down(&self) -> bool {
        self.klippy == KlippyState::Shutdown
    }

    /// A heater by its `HEATER=` name with its maximum target.
    fn named_heater_mut(&mut self, heater: &str) -> Result<(&mut Heater, f64), CommandError> {
        if let Some(extruder) = self.toolchanger.as_mut().and_then(|toolchanger| toolchanger.extra_extruder_mut(heater))
        {
            return Ok((extruder, MAX_EXTRUDER_TARGET));
        }
        match (heater, self.chamber.as_mut()) {
            ("extruder", _) => Ok((&mut self.extruder, MAX_EXTRUDER_TARGET)),
            ("heater_bed", _) => Ok((&mut self.bed, MAX_BED_TARGET)),
            ("chamber", Some(chamber)) => Ok((chamber, MAX_CHAMBER_TARGET)),
            _ => Err(CommandError::new(format!("Unknown heater '{heater}'"))),
        }
    }

    /// Starts a tuning: Klipper sets the target at once (`pheaters.set_temperature`, h l.110-113 refuses one outside
    /// the range) and then waits for the run to end.
    fn start_pid_run(&mut self, heater: &str, target: f64) -> Result<(), CommandError> {
        self.set_named_heater(heater, target)?;
        self.pid_run = Some(PidRun::new(heater, target));
        Ok(())
    }

    /// How long the answer of a `PID_CALIBRATE` takes in real time.
    pub fn pid_run_wait(&mut self) -> Duration {
        let Some(run) = self.pid_run.clone() else { return Duration::ZERO };
        let temperature =
            self.named_heater_mut(&run.heater).map_or(AMBIENT_TEMPERATURE, |(heater, _)| heater.temperature);
        Duration::from_secs_f64(run.duration_seconds(temperature, HEAT_RATE_PER_SECOND) / self.time_scale)
    }

    fn advance_pid_run(&mut self, seconds: f64) {
        let Some(mut run) = self.pid_run.take() else { return };
        let Ok((heater, _)) = self.named_heater_mut(&run.heater) else { return };
        match run.advance(heater.reading(), seconds) {
            pid_tuning::Step::Hold => {}
            pid_tuning::Step::Target(target) => heater.target = target,
            pid_tuning::Step::Done => {
                // `set_control` hands the heater back with target 0 (h l.127-132).
                heater.target = 0.0;
                self.calibration.set_pending(&pid_tuning::section_of(&run.heater), pid_tuning::found_options());
                return;
            }
        }
        self.pid_run = Some(run);
    }

    fn set_named_heater(&mut self, heater: &str, target: f64) -> Result<(), CommandError> {
        let (heater, maximum) = self.named_heater_mut(heater)?;
        heater.set_target(target, maximum)
    }

    fn set_velocity_limit(&mut self, limit: VelocityLimit) {
        let limits = &mut self.limits;
        limits.max_velocity = limit.velocity.unwrap_or(limits.max_velocity);
        limits.max_accel = limit.accel.unwrap_or(limits.max_accel);
        limits.square_corner_velocity = limit.square_corner_velocity.unwrap_or(limits.square_corner_velocity);
        limits.minimum_cruise_ratio = limit.minimum_cruise_ratio.unwrap_or(limits.minimum_cruise_ratio);
    }

    fn set_retraction(&mut self, change: RetractionChange) -> Result<(), CommandError> {
        let retraction =
            self.retraction.as_mut().ok_or_else(|| CommandError::new("Unknown command:\"SET_RETRACTION\""))?;
        retraction.retract_length = change.retract_length.unwrap_or(retraction.retract_length);
        retraction.retract_speed = change.retract_speed.unwrap_or(retraction.retract_speed);
        retraction.unretract_extra_length = change.unretract_extra_length.unwrap_or(retraction.unretract_extra_length);
        retraction.unretract_speed = change.unretract_speed.unwrap_or(retraction.unretract_speed);
        Ok(())
    }

    /// `SET_FILAMENT_SENSOR` is a mux command keyed by the name after the kind; an unknown name is an error (the
    /// wording follows `gcode.py` `_cmd_mux` and is assumed).
    fn set_filament_sensor(&mut self, name: &str, enabled: bool) -> Result<(), CommandError> {
        if name == crate::afc::VIRTUAL_BYPASS
            && let Some(afc) = self.afc.as_mut()
        {
            afc.set_virtual_bypass(enabled);
            return Ok(());
        }
        let object = self
            .object_names()
            .into_iter()
            .find(|object| {
                crate::machine::is_filament_sensor(object)
                    && object.split_once(' ').is_some_and(|(_, sensor)| sensor == name)
            })
            .ok_or_else(|| CommandError::new(format!("The value '{name}' is not valid for SENSOR")))?;
        if enabled {
            self.sensors_off.remove(&object);
        } else {
            self.sensors_off.insert(object);
        }
        Ok(())
    }

    fn apply_device(&mut self, command: DeviceCommand) -> Result<(), CommandError> {
        // `SET_FAN_SPEED` of a head's fan (`toolchanger.py` Z.837-838) is no device of the machine.
        if let DeviceCommand::SetFanSpeed { fan, speed } = &command
            && let Some(toolchanger) = self.toolchanger.as_mut()
            && toolchanger.set_head_fan_speed(fan, *speed).is_some()
        {
            return Ok(());
        }
        match self.devices.as_mut() {
            Some(devices) => devices.apply(command),
            None => Err(CommandError::new("Unknown command for this machine")),
        }
    }

    fn apply_mmu(&mut self, command: MmuCommand) -> Result<(), CommandError> {
        if let MmuCommand::ChangeTool { tool } = command {
            // AFC registers `T<n>` for its lanes.
            if let Some(result) = self.afc_change_tool(tool) {
                return result;
            }
            // With a tool changer `T<n>` mounts a tool instead of changing a gate; with Happy Hare as well only the
            // numbers of its tools do, the others are gates.
            if (self.mmu.is_none() || self.toolchanger_has_tool(tool))
                && let Some(result) = self.select_tool(tool)
            {
                return result;
            }
        }
        match self.mmu.as_mut() {
            Some(mmu) => mmu.apply(command, self.print_state.as_str()),
            None => Err(CommandError::new(format!("Unknown command:\"{}\"", command.gcode_name()))),
        }
    }

    /// Mirrors Klipper's `cmd_EXCLUDE_OBJECT` (klippy/extras/exclude_object.py): names are upper-cased, unknown
    /// names are accepted, the list stays sorted, and a missing NAME only lists the objects (not simulated here).
    /// Without the module the command is unknown and ignored.
    fn exclude_object(&mut self, name: &str) {
        if !self.profile.exclude_object || name.is_empty() {
            return;
        }
        let name = name.to_ascii_uppercase();
        if !self.excluded_objects.contains(&name) {
            self.excluded_objects.push(name);
            self.excluded_objects.sort();
        }
    }

    /// What `BED_MESH_CALIBRATE ADAPTIVE=1` finds in `exclude_object` (`bed_mesh.py` l.456-462).
    fn exclude_objects_for_mesh(&self) -> ExcludeObjects {
        if !self.profile.exclude_object {
            return ExcludeObjects::Disabled;
        }
        match print_objects::polygon_points(self.object_definitions()) {
            Some(points) => {
                ExcludeObjects::Defined { objects: print_objects::defined_count(self.object_definitions()), points }
            }
            None => ExcludeObjects::WithoutPolygon,
        }
    }

    /// Before the first print no file has defined objects.
    fn object_definitions(&self) -> Definitions {
        self.job.as_ref().map_or(Definitions::None, |job| job.object_definitions)
    }

    /// Klipper keeps the last object while the print is paused.
    fn current_object(&self) -> Option<&'static str> {
        if !self.print_state.is_active() {
            return None;
        }
        print_objects::current(self.object_definitions(), self.layers().0?, &self.excluded_objects)
    }

    fn ensure_running(&self) -> Result<(), CommandError> {
        match self.klippy {
            KlippyState::Ready => Ok(()),
            KlippyState::Shutdown => Err(CommandError::new("Klipper reports shutdown, restart required")),
        }
    }

    fn transition(&mut self, from: PrintState, to: PrintState) -> Result<(), CommandError> {
        self.ensure_running()?;
        if self.print_state != from {
            return Err(CommandError::new(format!("Print job is not {}", from.as_str())));
        }
        self.print_state = to;
        self.follow_mmu_pause();
        Ok(())
    }

    fn switch_heaters_off(&mut self) {
        self.extruder.target = 0.0;
        if let Some(toolchanger) = self.toolchanger.as_mut() {
            toolchanger.switch_heaters_off();
        }
        self.bed.target = 0.0;
    }

    fn advance_print(&mut self, seconds: f64) {
        match self.print_state {
            PrintState::Printing => {
                let layer_before = self.layers().0;
                let filament_before = self.filament_used();
                self.total_duration += seconds;
                self.print_duration += seconds;
                let filament = self.filament_used() - filament_before;
                self.follow_file();
                if let Some(afc) = self.afc.as_mut() {
                    afc.consume_filament(filament);
                }
                if self.progress() >= 1.0 {
                    self.print_state = PrintState::Complete;
                    self.end_job();
                } else if let (Some(before), Some(now)) = (layer_before, self.layers().0) {
                    // The slicer's `SET_PRINT_STATS_INFO CURRENT_LAYER=` runs Mainsail's override at every layer;
                    // a long tick of the simulation may pass several.
                    if (before + 1..=now).any(|layer| self.layer_pause.on_layer_change(layer)) {
                        self.print_state = PrintState::Paused;
                    }
                }
            }
            PrintState::Paused => self.total_duration += seconds,
            _ => {}
        }
    }

    fn home(&mut self, axes: &[Axis]) {
        self.nozzle = None;
        let axes = if axes.is_empty() { &ALL_AXES[..] } else { axes };
        for axis in axes {
            self.homed[axis.index()] = true;
            self.position[axis.index()] = AXIS_MINIMUM[axis.index()];
        }
        self.setup.note_home(axes.contains(&Axis::Z));
    }

    /// `SET_KINEMATIC_POSITION` (force_move.py l.117-135): exists only with `enable_force_move` (the profile option
    /// `force_move`). The toolhead is put there without moving; the axes of `SET_HOMED` count as homed, then those of
    /// `CLEAR_HOMED` as not (corexy.py l.38-46).
    fn set_kinematic_position(
        &mut self,
        position: [Option<f64>; 3],
        set_homed: &[Axis],
        clear_homed: &[Axis],
    ) -> Result<(), CommandError> {
        if !self.profile.force_move {
            return Err(CommandError::new("Unknown command:\"SET_KINEMATIC_POSITION\""));
        }
        for (index, value) in position.into_iter().enumerate() {
            self.position[index] = value.unwrap_or(self.position[index]);
        }
        for axis in set_homed {
            self.homed[axis.index()] = true;
        }
        for axis in clear_homed {
            self.homed[axis.index()] = false;
        }
        self.nozzle = None;
        Ok(())
    }

    fn move_toolhead(&mut self, movement: Move) -> Result<(), CommandError> {
        let mut target = self.position;
        for (axis, value) in movement.linear_axes() {
            let index = axis.index();
            if !self.homed[index] {
                return Err(CommandError::new("Must home axis first"));
            }
            let position = self.resolve(index, value);
            if !(AXIS_MINIMUM[index]..=AXIS_MAXIMUM[index]).contains(&position) {
                return Err(CommandError::new("Move out of range"));
            }
            target[index] = position;
        }
        if let Some(distance) = movement.e {
            if self.active_extruder_mut().reading() < MIN_EXTRUDE_TEMPERATURE {
                return Err(CommandError::new("Extrude below minimum temp"));
            }
            target[EXTRUDER_INDEX] = if self.relative_positioning || self.relative_extrusion {
                self.position[EXTRUDER_INDEX] + distance
            } else {
                distance
            };
        }
        if let Some(feed_rate) = movement.f.filter(|feed_rate| *feed_rate > 0.0) {
            self.feed_rate = feed_rate / 60.0;
        }
        // Only the time of a move of the extruder alone is followed, as the test extrusions are.
        if movement.linear_axes().next().is_none() {
            let length = (target[EXTRUDER_INDEX] - self.position[EXTRUDER_INDEX]).abs();
            self.extruding_seconds += length / (self.feed_rate * self.speed_factor);
        }
        self.position = target;
        if movement.x.is_some() || movement.y.is_some() {
            self.nozzle = None;
        }
        Ok(())
    }

    /// Where a G-code value takes the toolhead: an absolute value is in G-code coordinates, to which Klipper adds
    /// the G-code offset (`homing_origin`; klippy/extras/gcode_move.py `cmd_G1`).
    fn resolve(&self, index: usize, value: f64) -> f64 {
        if self.relative_positioning {
            self.position[index] + value
        } else {
            let origin = if index == Axis::Z.index() { self.z_offset } else { 0.0 };
            value + origin
        }
    }

    fn set_z_offset(&mut self, z: Option<f64>, z_adjust: Option<f64>) {
        if let Some(z) = z {
            self.z_offset = z;
        }
        if let Some(adjustment) = z_adjust {
            self.z_offset += adjustment;
        }
    }

    fn level_gantry(&mut self) -> Result<(), CommandError> {
        if !self.homed.iter().all(|homed| *homed) {
            return Err(CommandError::new("Must home axes first"));
        }
        self.gantry_leveled = true;
        Ok(())
    }

    fn progress(&self) -> f64 {
        self.job.as_ref().map_or(0.0, |job| (self.print_duration / job.estimated_time).min(1.0))
    }

    fn filament_used(&self) -> f64 {
        self.job.as_ref().map_or(0.0, |job| job.filament_total * self.progress())
    }

    fn layers(&self) -> (Option<u32>, Option<u32>) {
        match &self.job {
            Some(job) => {
                let layer = (self.progress() * f64::from(job.layer_count)).floor() as u32 + 1;
                (Some(layer.min(job.layer_count)), Some(job.layer_count))
            }
            None => (None, None),
        }
    }

    /// Where the print stands in the file and on the bed, from the share of the estimated time that has passed.
    fn print_spot(&self) -> Option<Spot> {
        let job = self.job.as_ref()?;
        let layer = self.layers().0?;
        let share = self.progress() * f64::from(job.layer_count) - f64::from(layer - 1);
        Some(job.text.spot(layer, share))
    }

    fn follow_file(&mut self) {
        self.nozzle = self.print_spot().map(|spot| spot.point);
    }

    /// `motion_report.live_position`: during a print the nozzle is on the line being printed.
    fn live_position(&self) -> [f64; 4] {
        let mut position = self.rounded_position();
        if let Some([x, y]) = self.nozzle {
            (position[0], position[1]) = (round(x, 3), round(y, 3));
        }
        position
    }

    fn homed_axes(&self) -> String {
        ALL_AXES.iter().filter(|axis| self.homed[axis.index()]).map(|axis| axis.letter()).collect()
    }

    /// The position in the file's coordinates: while a job runs the nozzle is at the top of the current layer.
    fn gcode_position(&self) -> [f64; 4] {
        let mut position = self.rounded_position();
        let layer_top = self.layers().0.zip(self.job.as_ref()).map(|(layer, job)| job.layer_tops[layer as usize - 1]);
        position[2] = layer_top.filter(|_| self.print_state.is_active()).unwrap_or(position[2] - self.z_offset);
        position.map(|value| round(value, 3))
    }

    fn rounded_position(&self) -> [f64; 4] {
        self.position.map(|value| round(value, 3))
    }
}

fn step_towards(current: f64, goal: f64, max_step: f64) -> f64 {
    if (goal - current).abs() <= max_step { goal } else { current + max_step * (goal - current).signum() }
}
