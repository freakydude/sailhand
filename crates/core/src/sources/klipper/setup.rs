//! What this Klipper has: read from `printer.objects.list` and, once per subscription, from its configuration (it
//! only changes with a restart, which subscribes again).

use super::calibration::{self, CalibrationSetup, GCODE_COMMANDS, GCODE_OBJECT};
use super::devices::{self, FanKind, WhiteChannel};
use super::eddy;
use super::filament_sensors::is_filament_sensor;
use super::heaters;
use super::leveling::Leveling;
use super::macros::{self, MacroDetails};
use super::setup_config::{self, ExtruderConfig, ProbeKind};
use super::tuning::TuningConfig;
use crate::sources::afc;
use crate::sources::fields::section;
use crate::sources::subscription::Subscription;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The sections a probe with a `z_offset` is configured in.
const PROBE_SECTIONS: [&str; 4] = ["probe", "bltouch", "smart_effector", "load_cell_probe"];
const HEATER_FIELDS: &[&str] = &["temperature", "target", "power"];
/// The object of a probe's drift calibration, named like the probe (`temperature_probe.py` l.126-134).
pub const DRIFT_PREFIX: &str = "temperature_probe ";
/// The Z endstop pin of a probe that homes Z (`docs/Eddy_Probe.md` l.363-365).
const PROBE_Z_ENDSTOP: &str = "probe:z_virtual_endstop";
/// The lists of `heaters` that tell the sensors apart from the heaters, see [`heaters::listed_sensors`].
pub(crate) const HEATERS_LISTS: &[&str] = &["available_heaters", "available_sensors", "available_monitors"];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Setup {
    pub leveling: Option<Leveling>,
    /// A probe (`probe`, `bltouch`, `smart_effector`, `probe_eddy_current`): the Z offset goes to the probe, else
    /// to the endstop.
    pub probe: bool,
    /// `max_z_velocity` of `[printer]` (mm/s), `None` if the file leaves it to Klipper's default.
    pub max_z_velocity: Option<f64>,
    /// `max_z_accel` of `[printer]` (mm/s²), `None` if the file leaves it to Klipper's default.
    pub max_z_accel: Option<f64>,
    /// Bed mesh, bed screws and the Z endstop, see [`CalibrationSetup`].
    pub calibration: CalibrationSetup,
    /// Additional heaters with a target temperature (`heater_generic`, additional extruders, `temperature_fan`), from
    /// Klipper's own lists in `heaters` (see [`Self::apply_heaters`]).
    pub extra_heaters: Vec<String>,
    /// Temperatures without a target, from Klipper's own lists in `heaters` (see [`Self::apply_heaters`]).
    pub temperature_sensors: Vec<String>,
    pub filament_sensors: Vec<String>,
    /// `fan`, `fan_generic`, `heater_fan` and `controller_fan` objects.
    pub fans: Vec<String>,
    /// LED objects (`led`, `neopixel`, `dotstar`, `pca9533`, `pca9632`), each its own config section; one object
    /// can be a chain of several chips.
    pub leds: Vec<String>,
    /// Which chips of each LED have a white channel, from the configuration.
    pub led_white: Vec<(String, WhiteChannel)>,
    /// The configured motion and extrusion values, for the expert tab.
    pub tuning: TuningConfig,
    /// `filament_diameter` of `[extruder]` in the configuration (mm), for the line widths of the print picture.
    pub filament_diameter: Option<f64>,
    /// Callable macros (excluding helper macros starting with `_`), in upper case.
    pub macros: Vec<String>,
    /// Parameters of each macro by upper-case name, read once from the configuration. Shared, because every
    /// snapshot carries the setup.
    pub macro_details: Arc<BTreeMap<String, MacroDetails>>,
    /// The tool numbers Klipper has a `T<n>` command for (macros, Happy Hare, toolchanger plugins alike), from
    /// `printer.gcode.help`; `None` until asked or when the answer failed.
    pub tool_commands: Option<Vec<usize>>,
    /// Klipper has the command `UNSELECT_TOOL` (a tool changer without `require_tool_present`); from the same answer.
    pub has_unselect_tool: bool,
    /// Klipper has the command `AFC_UNSELECT_TOOL` (AFC with its own tool changer, `[AFC_Toolchanger]`); from the same
    /// answer.
    pub has_afc_unselect_tool: bool,
    /// The name of the Eddy current probe (`[probe_eddy_current <name>]`), the `CHIP` of its commands. Klipper registers
    /// no `PROBE_CALIBRATE` for it.
    pub eddy_probe: Option<String>,
    /// `[save_variables]` is configured, so `SAVE_VARIABLE` keeps values across restarts.
    pub save_variables: bool,
    /// `z_offset` of the probe in the configuration (mm), the value a paper test is compared with.
    pub probe_z_offset: Option<f64>,
    /// `x_offset` and `y_offset` of that probe; Klipper lists the defaults (`probe.py` l.415).
    pub probe_xy_offset: Option<[f64; 2]>,
    /// `position_endstop` of `[stepper_z]` in the configuration (mm).
    pub z_position_endstop: Option<f64>,
    /// Klipper commands a macro replaced (`rename_existing`), in upper case; from `printer.gcode.help`.
    pub renamed_builtins: BTreeSet<String>,
    /// Every command Klipper lists in `printer.gcode.help`, in upper case; empty until asked.
    pub known_commands: BTreeSet<String>,
    /// `[temperature_probe <name>]` with the name of the Eddy probe: its drift calibration
    /// (`temperature_probe.py` l.126-134).
    pub eddy_drift: bool,
    /// `[stepper_z]` homes with `probe:z_virtual_endstop`: the probe needs its Z heights before Z can home
    /// (`docs/Eddy_Probe.md` l.361-370).
    pub z_homes_by_probe: bool,
    /// `[force_move]` with `enable_force_move: True`: only then `SET_KINEMATIC_POSITION` exists
    /// (`klippy/extras/force_move.py` l.42-47).
    pub force_move: bool,
    /// `max_temp` of the Eddy probe's `[temperature_probe]` (°C).
    pub drift_max_temp: Option<f64>,
    /// The extruders with their own stepper, for the rotation distance.
    pub extruders: Vec<ExtruderConfig>,
    /// The `AFC_stepper` objects by their names as written; `configfile.settings` only has them in lower case.
    pub lane_objects: Vec<String>,
    /// The AFC lanes with a motor of their own, for the rotation distance; in the order of the object list.
    pub lane_drives: Vec<LaneDrive>,
    /// `[resonance_tester]`, for the input shaper.
    pub resonance_tester: bool,
    /// The accelerometer sections (`adxl345`, `lis2dw toolhead`), for the hardware check and the resonances.
    pub accelerometers: Vec<String>,
    /// The probe unless it is an Eddy probe ([`Self::eddy_probe`]).
    pub probe_kind: Option<ProbeKind>,
    /// Every stepper by its full section name, for `STEPPER_BUZZ`.
    pub steppers: Vec<String>,
    /// A rail has an endstop pin, so Klipper has `QUERY_ENDSTOPS`.
    pub endstops: bool,
    /// The load cell sections (`load_cell`, `load_cell <name>`, `load_cell_probe`).
    pub load_cells: Vec<String>,
}

/// An AFC lane that drives its filament with its own stepper (`[AFC_stepper <lane>]`). AFC builds a Klipper
/// `ExtruderStepper` from the section (`AFC_stepper.py` L121 at 790e74d), whose stepper `force_move` knows by the
/// section's full name (`klippy/stepper.py` l.26, l.282-284).
#[derive(Debug, Clone, PartialEq)]
pub struct LaneDrive {
    /// The lane's name (`lane1`), which AFC's commands take as `LANE=`.
    pub lane: String,
    /// Its section as written (`AFC_stepper lane1`), which `FORCE_MOVE` takes as `STEPPER=`.
    pub section: String,
    /// `rotation_distance` in mm per turn as configured.
    pub rotation_distance: f64,
}

/// What sets the nozzle's Z zero, and so where a paper test or an applied babystep writes its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZReference {
    /// `z_offset` of a probe with `PROBE_CALIBRATE` and `Z_OFFSET_APPLY_PROBE` (`probe.py` `ProbeCommandHelper`).
    Probe,
    /// `position_endstop` of `[stepper_z]`, with `Z_ENDSTOP_CALIBRATE` and `Z_OFFSET_APPLY_ENDSTOP` (`manual_probe.py`).
    Endstop,
    /// An Eddy probe homing Z: no `PROBE_CALIBRATE` (`probe_eddy_current.py` l.1056, `can_set_z_offset=False`), its
    /// `Z_OFFSET_APPLY_PROBE` shifts the `calibrate` table, or `tap_z_offset` with `METHOD=tap` (l.302-328).
    Eddy,
}

impl Setup {
    /// Where the Z zero comes from: a Z endstop first, as `position_endstop` exists only when Z does not home on the
    /// probe (`stepper.py` l.340-343; a probe then only measures the bed), then a probe that is no Eddy, then an Eddy
    /// probe.
    pub fn z_reference(&self) -> Option<ZReference> {
        if self.calibration.z_endstop {
            Some(ZReference::Endstop)
        } else if self.probe && self.eddy_probe.is_none() {
            Some(ZReference::Probe)
        } else if self.eddy_probe.is_some() {
            Some(ZReference::Eddy)
        } else {
            None
        }
    }

    /// Whether a probe with a `z_offset` of its own stands beside a Z endstop: `position_endstop` sets the zero, and the
    /// `z_offset` shifts what the probe measures, such as the whole bed mesh (`manual_probe.py` l.18-22).
    pub fn probe_beside_endstop(&self) -> bool {
        self.z_reference() == Some(ZReference::Endstop) && self.probe && self.eddy_probe.is_none()
    }

    pub fn from_objects<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        let mut setup = Self::default();
        let mut leveling_objects = Vec::new();
        let objects: Vec<&str> = names.into_iter().collect();
        for &name in &objects {
            setup.calibration.note_object(name);
            let (kind, instance) = name.split_once(' ').map_or((name, None), |(kind, instance)| (kind, Some(instance)));
            match (kind, instance) {
                (_, None) if Leveling::objects().contains(&kind) => leveling_objects.push(kind),
                ("probe_eddy_current", _) => {
                    setup.probe = true;
                    setup.eddy_probe = setup.eddy_probe.take().or_else(|| eddy::instance(name).map(str::to_owned));
                }
                ("probe" | "bltouch" | "smart_effector", _) => setup.probe = true,
                ("save_variables", None) => setup.save_variables = true,
                // Known before subscribing, which needs them (`gcode.commands`); every loaded section is an object
                // under its name as written (`klippy.py` l.112).
                ("load_cell", _) | ("load_cell_probe", None) => setup.load_cells.push(name.to_owned()),
                _ if afc::is_stepper_lane(name) => setup.lane_objects.push(name.to_owned()),
                // What is only shown leaves out helpers; what changes behaviour (probe, leveling) counts above.
                _ if devices::is_hidden(name) => {}
                _ if FanKind::of(name).is_some() => setup.fans.push(name.to_owned()),
                _ if devices::is_led(name) => setup.leds.push(name.to_owned()),
                (_, Some(_)) if is_filament_sensor(kind) => setup.filament_sensors.push(name.to_owned()),
                ("gcode_macro", Some(macro_name)) => {
                    setup.macros.push(macro_name.to_ascii_uppercase());
                }
                _ => {}
            }
        }
        setup.leveling = Leveling::detect(&leveling_objects);
        setup.eddy_drift = setup.eddy_probe.as_ref().is_some_and(|name| setup.has_drift_object(&objects, name));
        setup.macros.sort();
        setup
    }

    /// What only the configuration tells: macro parameters, LEDs with white, the configured tuning values.
    pub fn apply_settings(&mut self, settings: Option<&Value>) {
        self.macro_details = Arc::new(macros::details_from_settings(settings));
        let section = |object: &str| settings.and_then(|settings| section(settings, "", object));
        self.led_white = self.leds.iter().map(|led| (led.clone(), devices::white_channel(section(led)))).collect();
        self.tuning = TuningConfig::from_settings(settings);
        let printer_value = |key: &str| section("printer").and_then(|printer| printer.get(key)).and_then(Value::as_f64);
        self.max_z_velocity = printer_value("max_z_velocity");
        self.max_z_accel = printer_value("max_z_accel");
        let value =
            |object: &str, key: &str| section(object).and_then(|values| values.get(key)).and_then(Value::as_f64);
        self.probe_z_offset = PROBE_SECTIONS.iter().find_map(|probe| value(probe, "z_offset"));
        self.probe_xy_offset =
            PROBE_SECTIONS.iter().find_map(|probe| Some([value(probe, "x_offset")?, value(probe, "y_offset")?]));
        self.z_position_endstop = value("stepper_z", "position_endstop");
        self.filament_diameter = value("extruder", "filament_diameter");
        self.calibration.apply_settings(settings);
        if self.eddy_probe.is_none() {
            self.eddy_probe = eddy::configured_name(settings).map(str::to_owned);
            self.probe |= self.eddy_probe.is_some();
        }
        let text = |object: &str, key: &str| section(object).and_then(|values| values.get(key)).and_then(Value::as_str);
        self.z_homes_by_probe =
            text("stepper_z", "endstop_pin").is_some_and(|pin| pin.trim().starts_with(PROBE_Z_ENDSTOP));
        self.force_move = section("force_move")
            .and_then(|values| values.get("enable_force_move"))
            .and_then(Value::as_bool)
            .unwrap_or_default();
        // Klipper does not list `probe_eddy_current` (see `configured_name`): the drift section is matched here too.
        let drift_section = self.eddy_probe.as_ref().map(|name| format!("{DRIFT_PREFIX}{name}"));
        self.eddy_drift |= drift_section.as_deref().and_then(section).is_some();
        self.drift_max_temp = drift_section.and_then(|drift| value(&drift, "max_temp"));
        self.extruders = setup_config::extruders(settings);
        self.lane_drives = settings.map_or_default(|settings| {
            self.lane_objects.iter().filter_map(|object| afc::lane_drive(settings, object)).collect()
        });
        self.resonance_tester = setup_config::resonance_tester(settings);
        self.accelerometers = setup_config::accelerometers(settings);
        self.probe_kind = setup_config::probe_kind(settings);
        self.steppers = setup_config::steppers(settings);
        self.endstops = setup_config::has_endstops(settings);
        let load_cells = setup_config::load_cells(settings);
        if !load_cells.is_empty() {
            self.load_cells = load_cells;
        }
    }

    /// Klipper lowers the section names in `configfile.settings` (`configfile.py` l.29-47) but registers `STEPPER=`,
    /// `CHIP=` and `LOAD_CELL=` under the name as written (`force_move.py` l.48-55, `adxl345.py` l.112-114,
    /// `load_cell.py` l.62-64), which `configfile.config` keeps (l.545-549); its pending items keep it too.
    pub fn apply_config(&mut self, config: Option<&Value>) {
        for names in [&mut self.steppers, &mut self.accelerometers, &mut self.load_cells] {
            setup_config::as_written(names, config);
        }
    }

    fn has_drift_object(&self, objects: &[&str], eddy: &str) -> bool {
        objects.iter().any(|object| object.strip_prefix(DRIFT_PREFIX) == Some(eddy))
    }

    /// Whether Klipper lists `command` in `printer.gcode.help`.
    pub fn knows_command(&self, command: &str) -> bool {
        self.known_commands.contains(&command.to_ascii_uppercase())
    }

    pub fn white_channel(&self, led: &str) -> WhiteChannel {
        self.led_white.iter().find(|(candidate, _)| candidate == led).map_or_default(|(_, white)| *white)
    }

    /// Channel levels `[red, green, blue, white]` for white light at `level` (0 to 1) on `led`, see
    /// [`WhiteChannel::white_light`].
    pub fn white_light(&self, led: &str, level: f64) -> [f64; 4] {
        self.white_channel(led).white_light(level)
    }

    pub fn has_macro(&self, name: &str) -> bool {
        self.macros.iter().any(|candidate| candidate.eq_ignore_ascii_case(name))
    }

    /// Whether Klipper's command list (`printer.gcode.help`) is known; without it no command can be ruled out.
    pub fn has_command_list(&self) -> bool {
        self.tool_commands.is_some()
    }

    /// Whether Klipper knows the command `T<tool>`; `None` without its command list.
    pub fn has_tool_command(&self, tool: usize) -> Option<bool> {
        self.tool_commands.as_ref().map(|tools| tools.contains(&tool))
    }

    /// A Klipper with these `T<n>` commands, for tests of the tools of a file.
    #[cfg(test)]
    pub(crate) fn with_tool_commands(tools: &[usize]) -> Self {
        Self { tool_commands: Some(tools.to_vec()), ..Self::default() }
    }

    /// A Klipper with nothing but these macros, for tests of the macro conventions.
    #[cfg(test)]
    pub(crate) fn with_macros(macros: &[&str]) -> Self {
        Self { macros: macros.iter().map(|name| name.to_ascii_uppercase()).collect(), ..Self::default() }
    }

    /// The additional heaters and the temperatures without a target as Klipper lists them in `heaters`
    /// ([`heaters::listed_extra_heaters`], [`heaters::listed_sensors`]); asked before subscribing, as the lists decide
    /// which objects to subscribe. They change only with a restart.
    pub fn apply_heaters(&mut self, heaters: Option<&Value>) {
        let sensors = heaters.map_or_default(heaters::listed_sensors);
        self.temperature_sensors = sensors.iter().map(|sensor| sensor.name.to_owned()).collect();
        let extra_heaters = heaters.map_or_default(heaters::listed_extra_heaters);
        self.extra_heaters = extra_heaters.into_iter().map(str::to_owned).collect();
    }

    /// Klipper's own objects and fields; `configfile.settings` holds the heater limits and is sent once, it does not
    /// change at runtime.
    pub(in crate::sources) fn subscribe(&self, subscription: &mut Subscription) {
        subscription.add("webhooks", None);
        subscription.add("print_stats", None);
        subscription.add("display_status", Some(&["progress", "message"]));
        subscription.add("virtual_sdcard", Some(&["progress", "is_active", "file_position"]));
        subscription.add("idle_timeout", Some(&["state"]));
        subscription.add(
            "toolhead",
            Some(&[
                "position",
                "homed_axes",
                "axis_minimum",
                "axis_maximum",
                "max_velocity",
                "max_accel",
                "square_corner_velocity",
                "minimum_cruise_ratio",
                "extruder",
            ]),
        );
        subscription.add("motion_report", Some(&["live_position", "live_velocity", "live_extruder_velocity"]));
        subscription.add("gcode_move", Some(&["gcode_position", "homing_origin", "speed_factor", "extrude_factor"]));
        subscription.add(
            "extruder",
            Some(&["temperature", "target", "power", "pressure_advance", "smooth_time", "can_extrude"]),
        );
        // `config` is the raw file text: `settings` also lists defaults, so only it tells what the file holds.
        subscription
            .add("configfile", Some(&["config", "save_config_pending", "save_config_pending_items", "settings"]));
        subscription.add("heater_bed", Some(HEATER_FIELDS));
        subscription.add("heaters", Some(HEATERS_LISTS));
        for leveling in Leveling::objects() {
            subscription.add(leveling, Some(&["applied"]));
        }
        for object in calibration::OBJECTS {
            // Only the probed points are shown; the interpolated `mesh_matrix` can be much larger.
            let mesh_fields = &["profile_name", "profiles", "mesh_min", "mesh_max", "probed_matrix"][..];
            subscription.add(object, (object == "bed_mesh").then_some(mesh_fields));
        }
        subscription.add(
            "firmware_retraction",
            Some(&["retract_length", "retract_speed", "unretract_extra_length", "unretract_speed"]),
        );
        // Unconditional like `exclude_object`: Klipper skips an object it does not have.
        subscription.add("z_thermal_adjust", Some(&["enabled", "current_z_adjust"]));
        subscription.add("exclude_object", Some(&["objects", "excluded_objects", "current_object"]));
        for heater in &self.extra_heaters {
            subscription.add(heater, None);
        }
        for sensor in &self.temperature_sensors {
            // A probe's drift calibration runs while `in_calibration` (`temperature_probe.py` l.446-462).
            let fields: &[&str] = if sensor.starts_with(DRIFT_PREFIX) {
                &["temperature", "measured_min_temp", "measured_max_temp", "in_calibration"]
            } else {
                &["temperature", "measured_min_temp", "measured_max_temp"]
            };
            subscription.add(sensor, Some(fields));
        }
        for fan in &self.fans {
            subscription.add(fan, Some(&["speed", "rpm"]));
        }
        for led in &self.leds {
            subscription.add(led, Some(&["color_data"]));
        }
        for sensor in &self.filament_sensors {
            subscription.add(sensor, Some(&["enabled", "filament_detected"]));
        }
        if !self.load_cells.is_empty() {
            // The load cell's calibration reports no state; Klipper has `TARE` and `CALIBRATE` only while it waits
            // (`load_cell.py` l.173-180, l.193-194), and `commands` lists what it has (`klippy/gcode.py` l.176-183).
            subscription.add(GCODE_OBJECT, Some(&[GCODE_COMMANDS]));
        }
    }
}

pub(super) fn is_additional_extruder(name: &str) -> bool {
    name.strip_prefix("extruder")
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Whether the answer of `printer.gcode.help` lists `command`.
pub fn lists_command(help: &Value, command: &str) -> bool {
    help.as_object().is_some_and(|commands| commands.keys().any(|key| key.eq_ignore_ascii_case(command)))
}

/// The commands a macro replaced: Klipper lists the renamed original as `Renamed builtin of 'X'`
/// (`gcode_macro.py` `handle_connect`, Klipper3d/klipper master l.169); the result holds the upper-case `X`.
pub fn renamed_builtins(help: &Value) -> BTreeSet<String> {
    const MARK: &str = "Renamed builtin of '";
    help.as_object()
        .into_iter()
        .flat_map(|commands| commands.values())
        .filter_map(Value::as_str)
        .filter_map(|text| text.strip_circumfix(MARK, '\''))
        .map(str::to_ascii_uppercase)
        .collect()
}

/// Every command of the answer of `printer.gcode.help`, in upper case.
pub fn command_names(help: &Value) -> BTreeSet<String> {
    help.as_object().into_iter().flat_map(|commands| commands.keys()).map(|key| key.to_ascii_uppercase()).collect()
}

/// The tool numbers of the `T<n>` commands in the answer of `printer.gcode.help` (command → help text), sorted.
pub fn tool_commands(help: &Value) -> Vec<usize> {
    let mut tools: Vec<usize> = help
        .as_object()
        .into_iter()
        .flat_map(|commands| commands.keys())
        .filter_map(|command| command.strip_prefix(['T', 't']))
        .filter(|number| !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()))
        .filter_map(|number| number.parse().ok())
        .collect();
    tools.sort_unstable();
    tools
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_z_zero_comes_from_a_probe_then_a_z_endstop_then_an_eddy_probe() {
        let with = |probe: bool, z_endstop: bool, eddy: bool| {
            let mut setup = Setup { probe, eddy_probe: eddy.then(|| "eddy".to_owned()), ..Setup::default() };
            setup.calibration.z_endstop = z_endstop;
            setup.z_reference()
        };
        assert_eq!(with(true, false, false), Some(ZReference::Probe));
        assert_eq!(with(true, true, false), Some(ZReference::Endstop), "a probe that only measures the bed");
        assert_eq!(with(false, true, false), Some(ZReference::Endstop));
        assert_eq!(with(true, true, true), Some(ZReference::Endstop), "an Eddy probe beside a Z endstop");
        assert_eq!(with(true, false, true), Some(ZReference::Eddy));
        assert_eq!(with(false, false, false), None);
    }

    #[test]
    fn the_configured_z_values_are_read_from_the_probe_and_the_z_stepper() {
        let mut setup = Setup::from_objects(["probe"]);
        let settings = serde_json::json!({ "bltouch": { "z_offset": 1.25 }, "stepper_z": { "position_endstop": 0.5 } });
        setup.apply_settings(Some(&settings));
        assert_eq!((setup.probe_z_offset, setup.z_position_endstop), (Some(1.25), Some(0.5)));
    }

    #[test]
    fn the_filament_diameter_is_read_from_the_extruder_section() {
        let mut setup = Setup::default();
        setup.apply_settings(Some(&serde_json::json!({ "extruder": { "filament_diameter": 2.85 } })));
        assert_eq!(setup.filament_diameter, Some(2.85));
        setup.apply_settings(Some(&serde_json::json!({})));
        assert_eq!(setup.filament_diameter, None);
    }

    #[test]
    fn lane_drives_are_the_stepper_lanes_with_a_motor_of_their_own() {
        let mut setup = Setup::from_objects([
            "AFC_stepper lane1",
            "AFC_lane lane2",
            "AFC_stepper lane3",
            "AFC_stepper lane4",
            "AFC_stepper Lane5",
        ]);
        setup.apply_settings(Some(&serde_json::json!({
            "afc_stepper lane1": { "step_pin": "PA1", "rotation_distance": 4.65 },
            "afc_lane lane2": { "rotation_distance": 4.65 },
            "afc_stepper lane3": { "rotation_distance": 4.65 },
            "afc_stepper lane4": { "step_pin": "PA4" },
            "afc_stepper lane5": { "step_pin": "PA5", "rotation_distance": 4.7 }
        })));
        let drive = |lane: &str, rotation_distance| LaneDrive {
            lane: lane.to_owned(),
            section: format!("AFC_stepper {lane}"),
            rotation_distance,
        };
        assert_eq!(setup.lane_drives, [drive("lane1", 4.65), drive("Lane5", 4.7)]);
        setup.apply_settings(Some(&serde_json::json!({})));
        assert!(setup.lane_drives.is_empty());
    }

    #[test]
    fn the_subscription_asks_for_the_file_position() {
        let available = ["virtual_sdcard".to_owned()];
        let mut subscription = Subscription::new(&available);
        Setup::default().subscribe(&mut subscription);
        let parameters = subscription.into_parameters();
        let fields = parameters.pointer("/objects/virtual_sdcard").and_then(Value::as_array).unwrap();
        assert!(fields.contains(&serde_json::json!("file_position")));
    }

    #[test]
    fn renamed_builtins_are_read_from_the_help_text() {
        let help = serde_json::json!({
            "_BED_MESH_CALIBRATE": "Renamed builtin of 'BED_MESH_CALIBRATE'",
            "G28": "Klipper command"
        });
        assert_eq!(renamed_builtins(&help), BTreeSet::from(["BED_MESH_CALIBRATE".to_owned()]));
    }

    #[test]
    fn load_cells_are_known_from_their_objects_so_the_subscription_watches_the_calibrations_commands() {
        let names = ["load_cell Scale", "load_cell_probe", "gcode"];
        let setup = Setup::from_objects(names);
        assert_eq!(setup.load_cells, ["load_cell Scale", "load_cell_probe"]);
        let available: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
        let mut subscription = Subscription::new(&available);
        setup.subscribe(&mut subscription);
        let parameters = subscription.into_parameters();
        assert_eq!(parameters.pointer("/objects/gcode/0"), Some(&serde_json::json!(GCODE_COMMANDS)));
    }

    #[test]
    fn section_names_are_taken_as_written_for_the_commands_that_name_them() {
        let mut setup = Setup::from_objects(["load_cell Scale"]);
        setup.apply_settings(Some(&serde_json::json!({
            "stepper_x": { "step_pin": "PF13" },
            "extruder_stepper belt": {},
            "lis2dw toolhead": {},
            "load_cell scale": { "sensor_type": "hx711" },
        })));
        setup.apply_config(Some(&serde_json::json!({
            "stepper_x": {}, "extruder_stepper Belt": {}, "lis2dw Toolhead": {}, "load_cell Scale": {},
        })));
        assert_eq!(setup.steppers, ["stepper_x", "extruder_stepper Belt"]);
        assert_eq!(setup.accelerometers, ["lis2dw Toolhead"]);
        assert_eq!(setup.load_cells, ["load_cell Scale"]);
    }

    #[test]
    fn the_white_channel_of_an_led_with_capitals_is_found_in_the_lower_case_section() {
        let mut setup = Setup::from_objects(["neopixel Case"]);
        setup.apply_settings(Some(&serde_json::json!({ "neopixel case": { "color_order": ["GRBW"] } })));
        assert_eq!(setup.white_channel("neopixel Case"), WhiteChannel::All);
    }

    #[test]
    fn an_eddy_probe_is_found_by_its_object_or_by_its_section() {
        let by_object = Setup::from_objects(["probe", "probe_eddy_current eddy", "probe_eddy_current _helper"]);
        assert!(by_object.probe);
        assert_eq!(by_object.eddy_probe.as_deref(), Some("eddy"));
        let mut by_section = Setup::from_objects(["probe"]);
        by_section.apply_settings(Some(&serde_json::json!({ "probe_eddy_current eddy": {} })));
        assert_eq!(by_section.eddy_probe.as_deref(), Some("eddy"));
        assert_eq!(Setup::from_objects(["probe"]).eddy_probe, None);
    }

    #[test]
    fn the_drift_calibration_is_found_when_the_eddy_probe_is_known_by_its_section_only() {
        let mut setup = Setup::from_objects(["probe", "temperature_probe eddy"]);
        assert!(!setup.eddy_drift, "the Eddy probe is not known yet");
        setup.apply_settings(Some(&serde_json::json!({ "probe_eddy_current eddy": {}, "temperature_probe eddy": {} })));
        assert!(setup.eddy_drift);
        let mut other = Setup::from_objects(["probe", "temperature_probe chamber"]);
        other.apply_settings(Some(
            &serde_json::json!({ "probe_eddy_current eddy": {}, "temperature_probe chamber": {} }),
        ));
        assert!(!other.eddy_drift, "a temperature probe named like another probe");
    }

    #[test]
    fn detects_optional_hardware_and_macros() {
        let setup = Setup::from_objects([
            "webhooks",
            "extruder",
            "heater_bed",
            "fan",
            "quad_gantry_level",
            "bed_mesh",
            "bltouch",
            "filament_switch_sensor runout",
            "gcode_macro PRINT_START",
            "gcode_macro load_filament",
            "gcode_macro _HELPER",
        ]);

        assert_eq!(setup.leveling, Some(Leveling::QuadGantry));
        assert!(setup.probe);
        assert_eq!(setup.fans, ["fan"]);
        assert_eq!(setup.filament_sensors, ["filament_switch_sensor runout"]);
        assert_eq!(setup.macros, ["LOAD_FILAMENT", "PRINT_START"]);
        assert!(setup.has_macro("load_filament"));
    }

    #[test]
    fn heaters_and_temperature_sensors_come_from_klippers_lists() {
        let mut setup = Setup::default();
        // Lists like those of Frank's Voron (2026-11-30), plus further heaters, a temperature fan, helpers and a frame
        // sensor.
        setup.apply_heaters(Some(&serde_json::json!({
            "available_heaters": ["heater_bed", "extruder", "extruder1", "heater_generic chamber", "heater_generic _dryer"],
            "available_sensors": [
                "temperature_sensor EDDY_PI2040", "temperature_probe EDDY", "heater_bed", "temperature_fan exhaust",
                "temperature_sensor _helper", "z_thermal_adjust", "extruder", "extruder1", "heater_generic chamber",
                "heater_generic _dryer",
            ],
            "available_monitors": ["tmc2240 stepper_x"],
        })));
        assert_eq!(setup.extra_heaters, ["extruder1", "heater_generic chamber", "temperature_fan exhaust"]);
        assert_eq!(
            setup.temperature_sensors,
            ["temperature_sensor EDDY_PI2040", "temperature_probe EDDY", "z_thermal_adjust", "tmc2240 stepper_x"]
        );
        setup.apply_heaters(None);
        assert!(setup.extra_heaters.is_empty() && setup.temperature_sensors.is_empty());
    }

    #[test]
    fn helper_sections_are_not_shown_but_still_count() {
        let setup = Setup::from_objects([
            "fan",
            "fan_generic _exhaust",
            "heater_fan _hotend",
            "controller_fan _mcu",
            "heater_generic _chamber",
            "temperature_fan _electronics",
            "temperature_sensor _mcu",
            "neopixel _status",
            "filament_switch_sensor _runout",
            "gcode_macro _HELPER",
            "probe_eddy_current _scanner",
        ]);

        assert_eq!(setup.fans, ["fan"]);
        assert!(setup.extra_heaters.is_empty() && setup.temperature_sensors.is_empty());
        assert!(setup.leds.is_empty() && setup.filament_sensors.is_empty() && setup.macros.is_empty());
        assert!(setup.probe);
    }

    #[test]
    fn quad_gantry_level_wins_over_z_tilt() {
        let leveling = |objects: &[&str]| Setup::from_objects(objects.iter().copied()).leveling;

        assert_eq!(leveling(&["z_tilt"]), Some(Leveling::ZTilt));
        assert_eq!(leveling(&["z_tilt", "quad_gantry_level"]), Some(Leveling::QuadGantry));
        assert_eq!(leveling(&["extruder"]), None);
    }

    #[test]
    fn tool_commands_are_the_t_commands_of_the_help() {
        let help =
            serde_json::json!({"T0": "G-Code macro", "T2": "Change tool", "TURN_OFF_HEATERS": "Off", "G28": "Home"});

        assert_eq!(tool_commands(&help), [0, 2]);
        assert_eq!(tool_commands(&Value::Null), Vec::<usize>::new());
        assert!(lists_command(&help, "T0"));
        assert!(!lists_command(&help, "UNSELECT_TOOL"));
    }
}
