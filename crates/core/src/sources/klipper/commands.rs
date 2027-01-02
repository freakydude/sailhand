//! What Klipper is told: its methods behind Moonraker's `printer.*` and its own G-code. G-code of the plugins and
//! macros reaches Klipper through [`run_gcode`] as well.

use super::moves::PlannedMove;
use super::{BED_HEATER, EddyTap, FanKind, NOZZLE_HEATER, TestZ};
use crate::moonraker::Call;
use serde_json::json;

/// G-code feed rates are in mm/min, the speeds here in mm/s.
const SECONDS_PER_MINUTE: f64 = 60.0;
/// Fan speed in G-code (`M106 S`) runs from 0 to 255.
const FAN_PWM_MAX: f64 = 255.0;
/// The G-code state Sailhand's moves save and restore.
const MOVE_STATE: &str = "sailhand_move";
/// The G-code state saved while another extruder than the active one moves.
const OTHER_EXTRUDER_STATE: &str = "sailhand_other_extruder";

pub const DISABLE_MOTORS: &str = "M84";
pub const ACTIVATE_EXTRUDER: &str = "ACTIVATE_EXTRUDER";
pub const QUAD_GANTRY_LEVEL: &str = "QUAD_GANTRY_LEVEL";
pub const Z_TILT_ADJUST: &str = "Z_TILT_ADJUST";
pub const SET_GCODE_OFFSET: &str = "SET_GCODE_OFFSET";
pub const RESET_Z_OFFSET: &str = "SET_GCODE_OFFSET Z=0 MOVE=1";
pub const APPLY_Z_OFFSET_TO_PROBE: &str = "Z_OFFSET_APPLY_PROBE";
pub const APPLY_Z_OFFSET_TO_ENDSTOP: &str = "Z_OFFSET_APPLY_ENDSTOP";
/// An Eddy probe's `Z_OFFSET_APPLY_PROBE` changes `tap_z_offset` with it (`probe_eddy_current.py` l.316-323).
pub const APPLY_Z_OFFSET_TO_TAP: &str = "Z_OFFSET_APPLY_PROBE METHOD=tap";
pub const SAVE_CONFIG: &str = "SAVE_CONFIG";
/// Forgets the file of the print: `print_stats` goes back to standby; stops a running print
/// (`klippy/extras/virtual_sdcard.py`, `cmd_SDCARD_RESET_FILE`).
pub const SDCARD_RESET_FILE: &str = "SDCARD_RESET_FILE";
pub const BED_MESH_CALIBRATE: &str = "BED_MESH_CALIBRATE";
/// Measures the twist of an axis (`[axis_twist_compensation]`); the start clears that axis's compensation at once.
pub const AXIS_TWIST_CALIBRATE: &str = "AXIS_TWIST_COMPENSATION_CALIBRATE";
pub const BED_MESH_CLEAR: &str = "BED_MESH_CLEAR";
pub const SCREWS_TILT_CALCULATE: &str = "SCREWS_TILT_CALCULATE";
pub const BED_SCREWS_ADJUST: &str = "BED_SCREWS_ADJUST";
pub const PROBE_CALIBRATE: &str = "PROBE_CALIBRATE";
pub const Z_ENDSTOP_CALIBRATE: &str = "Z_ENDSTOP_CALIBRATE";
pub const PID_CALIBRATE: &str = "PID_CALIBRATE";
pub const HOME: &str = "G28";
pub const EDDY_CALIBRATE: &str = "PROBE_EDDY_CURRENT_CALIBRATE";
pub const EDDY_DRIVE_CURRENT: &str = "LDC_CALIBRATE_DRIVE_CURRENT";
pub const EDDY_TAP_CALIBRATE: &str = "PROBE_EDDY_CURRENT_TAP_CALIBRATE";
/// Drift calibration of a probe; `PROBE=` and `TARGET=` are required (`temperature_probe.py` l.357, `gcode.py`
/// l.317-322).
pub const DRIFT_CALIBRATE: &str = "TEMPERATURE_PROBE_CALIBRATE";
/// Registered only while a drift calibration runs (`temperature_probe.py` l.369-377).
pub const DRIFT_NEXT: &str = "TEMPERATURE_PROBE_NEXT";
pub const DRIFT_COMPLETE: &str = "TEMPERATURE_PROBE_COMPLETE";
/// Klipper registers these only while `manual_probe` or `bed_screws` waits.
pub const ACCEPT: &str = "ACCEPT";
pub const ADJUSTED: &str = "ADJUSTED";
pub const ABORT: &str = "ABORT";
/// Without `DISTANCE=` only asks; both answer with the value in use (`klippy/kinematics/extruder.py` l.111-131).
pub const ROTATION_DISTANCE: &str = "SET_EXTRUDER_ROTATION_DISTANCE";
/// Registered with `[resonance_tester]` (`klippy/extras/resonance_tester.py` l.288-297).
pub const SHAPER_CALIBRATE: &str = "SHAPER_CALIBRATE";
pub const MEASURE_AXES_NOISE: &str = "MEASURE_AXES_NOISE";
/// Registered for each accelerometer (`klippy/extras/adxl345.py` l.116-139).
pub const ACCELEROMETER_QUERY: &str = "ACCELEROMETER_QUERY";
/// Registered with the first endstop of a rail (`klippy/extras/query_endstops.py` l.17-18, `klippy/stepper.py`
/// l.338-339).
pub const QUERY_ENDSTOPS: &str = "QUERY_ENDSTOPS";
/// Registered for every stepper with its full section name as `STEPPER=` (`klippy/extras/force_move.py` l.48-55).
pub const STEPPER_BUZZ: &str = "STEPPER_BUZZ";
/// Registered with every probe (`klippy/extras/probe.py` l.47-67).
pub const QUERY_PROBE: &str = "QUERY_PROBE";
pub const PROBE: &str = "PROBE";
pub const PROBE_ACCURACY: &str = "PROBE_ACCURACY";
/// Registered with `[bltouch]` (`klippy/extras/bltouch.py` l.66-69).
pub const BLTOUCH_DEBUG: &str = "BLTOUCH_DEBUG";
/// Reports the position in every coordinate system (`klippy/extras/gcode_move.py` l.263-291).
pub const GET_POSITION: &str = "GET_POSITION";
/// Registered for each load cell with `LOAD_CELL=<last word of its section>` (`klippy/extras/load_cell.py` l.61-84).
pub const LOAD_CELL_DIAGNOSTIC: &str = "LOAD_CELL_DIAGNOSTIC";
pub const LOAD_CELL_CALIBRATE: &str = "LOAD_CELL_CALIBRATE";
/// Registered only while `LOAD_CELL_CALIBRATE` waits, beside `ACCEPT` and `ABORT` (`klippy/extras/load_cell.py`
/// l.173-180).
pub const LOAD_CELL_TARE: &str = "TARE";
pub const LOAD_CELL_GRAMS: &str = "CALIBRATE";
/// Registered with `[load_cell_probe]` (`klippy/extras/load_cell_probe.py` l.629-633).
pub const LOAD_CELL_TEST_TAP: &str = "LOAD_CELL_TEST_TAP";
/// Registered with `[bed_tilt]` that has `points` (`klippy/extras/bed_tilt.py` l.18-19, l.55-57).
pub const BED_TILT_CALIBRATE: &str = "BED_TILT_CALIBRATE";
/// Registered with `[delta_calibrate]` (`klippy/extras/delta_calibrate.py` l.123-124).
pub const DELTA_CALIBRATE: &str = "DELTA_CALIBRATE";
/// Registered with `[endstop_phase]` or any `[endstop_phase <stepper>]` (`klippy/extras/endstop_phase.py` l.67,
/// l.138-140).
pub const ENDSTOP_PHASE_CALIBRATE: &str = "ENDSTOP_PHASE_CALIBRATE";

/// A parameter value Klipper reads as one: its extended commands split like a shell, so a name with a space
/// (`extruder_stepper belt`) goes in quotes (`klippy/gcode.py` l.266-274).
pub fn parameter_value(value: &str) -> String {
    if value.contains(char::is_whitespace) { format!("\"{value}\"") } else { value.to_owned() }
}

/// Runs a G-code script, Klipper's own or that of a plugin or macro.
pub fn run_gcode(script: impl Into<String>) -> Call {
    Call::with("printer.gcode.script", json!({ "script": script.into() }))
}

pub fn start_print(filename: &str) -> Call {
    Call::with("printer.print.start", json!({ "filename": filename }))
}

pub fn pause_print() -> Call {
    Call::new("printer.print.pause")
}

pub fn resume_print() -> Call {
    Call::new("printer.print.resume")
}

pub fn cancel_print() -> Call {
    Call::new("printer.print.cancel")
}

pub fn emergency_stop() -> Call {
    Call::new("printer.emergency_stop")
}

pub fn restart() -> Call {
    Call::new("printer.restart")
}

pub fn firmware_restart() -> Call {
    Call::new("printer.firmware_restart")
}

/// `G28` for all axes or none selected, else only the selected ones.
pub fn home(x: bool, y: bool, z: bool) -> String {
    if x && y && z || !(x || y || z) {
        return HOME.to_owned();
    }
    let axes: Vec<&str> = [(x, "X"), (y, "Y"), (z, "Z")]
        .into_iter()
        .filter_map(|(selected, letter)| selected.then_some(letter))
        .collect();
    format!("{HOME} {}", axes.join(" "))
}

/// Moves to G-code coordinates and leaves the positioning mode (G90/G91) and the feed rate as they were, like
/// Mainsail's jog (`SAVE_GCODE_STATE NAME=_ui_movement`, src/components/mixins/control.ts). If Klipper refuses the
/// `G1`, it skips the rest of the script, so the mode left behind is G90, Klipper's default, not G91.
pub fn move_axes(planned: &PlannedMove) -> String {
    let axes: Vec<String> =
        planned.targets.iter().map(|target| format!("{}{}", target.axis.letter(), number(target.gcode))).collect();
    format!(
        "SAVE_GCODE_STATE NAME={MOVE_STATE}\nG90\nG1 {} F{}\nRESTORE_GCODE_STATE NAME={MOVE_STATE}",
        axes.join(" "),
        number(planned.speed * SECONDS_PER_MINUTE)
    )
}

/// Switches Z on where it stands and takes that as `z` mm (`docs/Eddy_Probe.md` l.393-399). `SET_HOMED=Z` leaves X and
/// Y alone, which count as homed otherwise (`force_move.py` l.125).
pub fn set_z_position(z: f64) -> String {
    format!("SET_STEPPER_ENABLE STEPPER=stepper_z\nSET_KINEMATIC_POSITION Z={} SET_HOMED=Z", number(z))
}

/// The name Klipper registers a `register_mux_command` under for a section `<kind> <name>`: the last word of the
/// section name (`heaters.py` l.25 and l.67, `fan_generic.py` l.14, `led.py` l.29, `filament_switch_sensor.py` l.11,
/// all `config.get_name().split()[-1]`). Section names may have several words.
fn registered_name(object: &str) -> &str {
    let name = object.split_once(' ').map_or(object, |(_, name)| name);
    name.split_whitespace().next_back().unwrap_or(name)
}

/// Like [`registered_name`], but for the sections Klipper registers under the first word after the kind
/// (`temperature_fan.py` l.15 and `output_pin.py` l.230, `config.get_name().split()[1]`).
fn first_word_name(object: &str) -> &str {
    let name = object.split_once(' ').map_or(object, |(_, name)| name);
    name.split_whitespace().next().unwrap_or(name)
}

/// G-code for a target temperature, matching the kind of heater; below zero is off. `M104` names `T0`, because without
/// it Klipper heats the active extruder, which is another one once a tool changer has mounted a second head.
pub fn heater_target(heater: &str, target: f64) -> String {
    let target = number(target);
    match heater.split_once(' ') {
        None if heater == NOZZLE_HEATER => format!("M104 T0 S{target}"),
        None if heater == BED_HEATER => format!("M140 S{target}"),
        Some(("temperature_fan", _)) => {
            format!("SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN={} TARGET={target}", first_word_name(heater))
        }
        _ => format!("SET_HEATER_TEMPERATURE HEATER={} TARGET={target}", registered_name(heater)),
    }
}

/// `M106` for the part fan, `SET_FAN_SPEED` for a generic fan; the others cannot be set. `speed` from 0 to 1.
pub fn fan_speed(fan: &str, speed: f64) -> Option<String> {
    let speed = speed.clamp(0.0, 1.0);
    match FanKind::of(fan)? {
        FanKind::Part => Some(format!("M106 S{}", (speed * FAN_PWM_MAX).round())),
        FanKind::Generic => Some(format!("SET_FAN_SPEED FAN={} SPEED={:.2}", registered_name(fan), speed)),
        FanKind::Heater | FanKind::Controller => None,
    }
}

/// `SET_LED` with every channel from 0 to 1, in the order red, green, blue, white.
pub fn set_led(led: &str, [red, green, blue, white]: [f64; 4]) -> String {
    let channel = |value: f64| format!("{:.2}", value.clamp(0.0, 1.0));
    format!(
        "SET_LED LED={} RED={} GREEN={} BLUE={} WHITE={} SYNC=0",
        registered_name(led),
        channel(red),
        channel(green),
        channel(blue),
        channel(white)
    )
}

/// Babystepping: moves the nozzle at once by `delta`.
pub fn adjust_z_offset(delta: f64) -> String {
    format!("SET_GCODE_OFFSET Z_ADJUST={} MOVE=1", number(delta))
}

pub fn speed_factor(percent: f64) -> String {
    format!("M220 S{}", percent.max(1.0).round())
}

/// Relative extrusion; `length` below zero retracts, the sign of `speed` does not count. Leaves the extrusion mode and
/// the feed rate as they were, like [`move_axes`], so a macro or console line that expects absolute E still works.
pub fn extrude(length: f64, speed: f64) -> String {
    format!("SAVE_GCODE_STATE NAME={MOVE_STATE}\n{}\nRESTORE_GCODE_STATE NAME={MOVE_STATE}", extrusion(length, speed))
}

/// [`extrude`] that answers only once the filament has moved.
pub fn extrude_and_wait(length: f64, speed: f64) -> String {
    format!("{}\nM400", extrude(length, speed))
}

/// Turns one stepper alone, by the name Klipper registers it with (its section as written), without any check of
/// temperature or extrude limit. Only with `enable_force_move` (`klippy/extras/force_move.py` l.56-57, l.108-117).
pub fn force_move(stepper: &str, distance: f64, velocity: f64) -> String {
    format!(
        "FORCE_MOVE STEPPER={} DISTANCE={} VELOCITY={}",
        parameter_value(stepper),
        number(distance),
        number(velocity)
    )
}

/// Makes `extruder` the one the toolhead moves (`ACTIVATE_EXTRUDER`, registered per extruder: Klipper 716ec7c2
/// `klippy/kinematics/extruder.py` l.189, 281-289). The name is a section name, one word.
pub fn activate_extruder(extruder: &str) -> Option<String> {
    (!extruder.is_empty() && !extruder.contains(char::is_whitespace))
        .then(|| format!("{ACTIVATE_EXTRUDER} EXTRUDER={extruder}"))
}

/// [`extrude`] with `extruder`, which is not the active one, then back to `active`. `ACTIVATE_EXTRUDER` resets the E
/// base and the extrusion factor (M221) to 1 (Klipper 716ec7c2 `klippy/gcode_move.py` l.75-78); the restored G-code
/// state brings both back (Klipper G-Codes: `SAVE_GCODE_STATE` keeps the extruder override and the E position).
pub fn extrude_with(extruder: &str, active: &str, length: f64, speed: f64) -> Option<String> {
    Some(format!(
        "SAVE_GCODE_STATE NAME={OTHER_EXTRUDER_STATE}\n{}\n{}\n{}\nRESTORE_GCODE_STATE NAME={OTHER_EXTRUDER_STATE}",
        activate_extruder(extruder)?,
        extrusion(length, speed),
        activate_extruder(active)?
    ))
}

fn extrusion(length: f64, speed: f64) -> String {
    format!("M83\nG1 E{} F{}", number(length), number(speed.abs() * SECONDS_PER_MINUTE))
}

/// Switches a filament sensor; `name` is the section name after the kind, of which Klipper registers the last word
/// (`filament_switch_sensor.py` l.11 and l.39).
pub fn set_filament_sensor(name: &str, enable: bool) -> Option<String> {
    let name = name.split_whitespace().next_back()?;
    Some(format!("SET_FILAMENT_SENSOR SENSOR={name} ENABLE={}", u8::from(enable)))
}

/// `EXCLUDE_OBJECT` reads the name up to the next space, so names with spaces cannot be excluded.
pub fn exclude_object(name: &str) -> Option<String> {
    (!name.is_empty() && !name.contains(char::is_whitespace)).then(|| format!("EXCLUDE_OBJECT NAME={name}"))
}

/// Why a name cannot be given to `BED_MESH_PROFILE SAVE=`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeshNameProblem {
    Empty,
    /// Klipper splits parameters at whitespace.
    Whitespace,
    /// `bed_mesh.py` refuses to save to `default`, the profile `BED_MESH_CALIBRATE` writes.
    Reserved,
}

pub const DEFAULT_MESH_PROFILE: &str = "default";

fn usable_profile(profile: &str) -> bool {
    !profile.is_empty() && !profile.contains(char::is_whitespace)
}

pub fn mesh_name_problem(profile: &str) -> Option<MeshNameProblem> {
    if profile.is_empty() {
        Some(MeshNameProblem::Empty)
    } else if profile.contains(char::is_whitespace) {
        Some(MeshNameProblem::Whitespace)
    } else if profile == DEFAULT_MESH_PROFILE {
        Some(MeshNameProblem::Reserved)
    } else {
        None
    }
}

/// Klipper splits parameters at whitespace, so a profile name with a space cannot be loaded this way.
pub fn load_bed_mesh(profile: &str) -> Option<String> {
    usable_profile(profile).then(|| format!("BED_MESH_PROFILE LOAD={profile}"))
}

/// Saves the active mesh as `profile` for this session; `SAVE_CONFIG` keeps it.
pub fn save_bed_mesh(profile: &str) -> Option<String> {
    mesh_name_problem(profile).is_none().then(|| format!("BED_MESH_PROFILE SAVE={profile}"))
}

/// Removes `profile` for this session; `SAVE_CONFIG` removes it from the configuration.
pub fn remove_bed_mesh(profile: &str) -> Option<String> {
    usable_profile(profile).then(|| format!("BED_MESH_PROFILE REMOVE={profile}"))
}

/// The setup steps of an Eddy probe take its section name as `CHIP` (`ldc1612.py` and `probe_eddy_current.py`, mux
/// commands by chip name); Klipper splits parameters at whitespace, so a name with a space cannot be used.
fn eddy_command(command: &str, chip: &str, parameters: &str) -> Option<String> {
    usable_profile(chip).then(|| format!("{command} CHIP={chip}{parameters}"))
}

/// `PID_CALIBRATE` (`pid_calibrate.py` l.20-27: `HEATER` and `TARGET` are required). `HEATER` is the name the heater
/// manager knows, the section name without its kind (`heater_generic chamber` is `chamber`); the bed's and the
/// nozzle's are `heater_bed` and `extruder`.
pub fn pid_calibrate(heater: &str, target: f64) -> String {
    let name = heater.rsplit(' ').next().unwrap_or(heater);
    format!("{PID_CALIBRATE} HEATER={name} TARGET={}", number(target))
}

/// Measures the drive current of the sensor; Klipper then asks for `SAVE_CONFIG` (`reg_drive_current`).
pub fn eddy_drive_current(chip: &str) -> Option<String> {
    eddy_command(EDDY_DRIVE_CURRENT, chip, "")
}

/// Measures the Z heights; Klipper waits in `manual_probe` for the paper test, then drives for minutes (`calibrate`).
pub fn eddy_calibrate(chip: &str) -> Option<String> {
    eddy_command(EDDY_CALIBRATE, chip, "")
}

/// One step of the tap calibration (`tap_threshold` is set by `verify`); Klipper checks the order. It takes no `CHIP`
/// (`probe_eddy_current.py` l.340, `TAP=` only).
pub fn eddy_tap(step: EddyTap) -> String {
    format!("{EDDY_TAP_CALIBRATE} TAP={}", step.parameter())
}

pub fn test_z(step: TestZ) -> String {
    match step {
        TestZ::By(distance) => format!("TESTZ Z={}", number(distance)),
        TestZ::BisectUp => "TESTZ Z=+".to_owned(),
        TestZ::BisectDown => "TESTZ Z=-".to_owned(),
        TestZ::ToTriedAbove => "TESTZ Z=++".to_owned(),
        TestZ::ToTriedBelow => "TESTZ Z=--".to_owned(),
    }
}

/// Number without redundant decimal places, the way Klipper likes it.
fn number(value: f64) -> String {
    let rounded = (value * 10_000.0).round() / 10_000.0;
    let text = format!("{rounded:.4}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn homing_selects_axes() {
        assert_eq!(home(true, true, false), "G28 X Y");
        assert_eq!(home(true, true, true), "G28");
        assert_eq!(home(false, false, true), "G28 Z");
        assert_eq!(home(false, false, false), "G28");
    }

    #[test]
    fn the_eddy_steps_name_the_chip() {
        assert_eq!(eddy_drive_current("eddy").as_deref(), Some("LDC_CALIBRATE_DRIVE_CURRENT CHIP=eddy"));
        assert_eq!(eddy_calibrate("eddy").as_deref(), Some("PROBE_EDDY_CURRENT_CALIBRATE CHIP=eddy"));
        assert_eq!(eddy_calibrate("my eddy"), None);
        assert_eq!(eddy_tap(EddyTap::Refine), "PROBE_EDDY_CURRENT_TAP_CALIBRATE TAP=refine");
    }

    #[test]
    fn a_filament_sensor_is_switched_by_its_name() {
        assert_eq!(set_filament_sensor("runout", false).as_deref(), Some("SET_FILAMENT_SENSOR SENSOR=runout ENABLE=0"));
        assert_eq!(
            set_filament_sensor("unit0:mmu_exit_1", true).as_deref(),
            Some("SET_FILAMENT_SENSOR SENSOR=unit0:mmu_exit_1 ENABLE=1")
        );
        assert_eq!(
            set_filament_sensor("my sensor", true).as_deref(),
            Some("SET_FILAMENT_SENSOR SENSOR=sensor ENABLE=1")
        );
        assert_eq!(set_filament_sensor("", true), None);
    }

    #[test]
    fn exclude_object_names_the_object() {
        assert_eq!(exclude_object("Benchy_0").as_deref(), Some("EXCLUDE_OBJECT NAME=Benchy_0"));
        assert_eq!(exclude_object("Part 2"), None);
        assert_eq!(exclude_object(""), None);
    }

    #[test]
    fn a_move_keeps_the_positioning_mode_of_whoever_moved_before() {
        use crate::sources::klipper::Axis;
        use crate::sources::klipper::moves::AxisTarget;
        let target = |axis, gcode| AxisTarget { axis, gcode, toolhead: gcode };
        let planned = PlannedMove {
            targets: vec![target(Axis::X, 12.5), target(Axis::Y, 0.00004)],
            speed: 25.0,
            seconds: 0.5,
            refused: false,
        };
        assert_eq!(
            move_axes(&planned),
            "SAVE_GCODE_STATE NAME=sailhand_move\nG90\nG1 X12.5 Y0 F1500\nRESTORE_GCODE_STATE NAME=sailhand_move"
        );
    }

    #[test]
    fn heater_targets_use_matching_gcode() {
        assert_eq!(heater_target("extruder", 210.0), "M104 T0 S210");
        assert_eq!(heater_target("heater_bed", 0.0), "M140 S0");
        assert_eq!(heater_target("heater_generic chamber", 45.5), "SET_HEATER_TEMPERATURE HEATER=chamber TARGET=45.5");
        assert_eq!(
            heater_target("temperature_fan nevermore", 40.0),
            "SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=nevermore TARGET=40"
        );
        assert_eq!(heater_target("extruder1", 200.0), "SET_HEATER_TEMPERATURE HEATER=extruder1 TARGET=200");
    }

    #[test]
    fn a_heater_with_several_words_is_named_by_its_last_word() {
        assert_eq!(heater_target("heater_generic my chamber", 45.0), "SET_HEATER_TEMPERATURE HEATER=chamber TARGET=45");
    }

    #[test]
    fn a_temperature_fan_with_several_words_is_named_by_its_first_word() {
        assert_eq!(
            heater_target("temperature_fan my nevermore", 40.0),
            "SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=my TARGET=40"
        );
    }

    #[test]
    fn a_fan_and_a_led_with_several_words_are_named_by_their_last_word() {
        assert_eq!(fan_speed("fan_generic my exhaust", 0.5).as_deref(), Some("SET_FAN_SPEED FAN=exhaust SPEED=0.50"));
        assert_eq!(
            set_led("neopixel my strip", [1.0, 0.0, 0.0, 0.0]),
            "SET_LED LED=strip RED=1.00 GREEN=0.00 BLUE=0.00 WHITE=0.00 SYNC=0"
        );
    }

    #[test]
    fn only_part_and_generic_fans_can_be_set() {
        assert_eq!(fan_speed("fan", 0.5).as_deref(), Some("M106 S128"));
        assert_eq!(fan_speed("fan_generic nevermore", 0.4).as_deref(), Some("SET_FAN_SPEED FAN=nevermore SPEED=0.40"));
        assert_eq!(fan_speed("fan", 1.5).as_deref(), Some("M106 S255"));
        assert_eq!(fan_speed("heater_fan hotend", 1.0), None);
    }

    #[test]
    fn leds_get_every_channel_clamped() {
        assert_eq!(
            set_led("neopixel sb", [1.2, 0.5, 0.0, -1.0]),
            "SET_LED LED=sb RED=1.00 GREEN=0.50 BLUE=0.00 WHITE=0.00 SYNC=0"
        );
    }

    #[test]
    fn tuning_and_extrusion_gcode() {
        assert_eq!(adjust_z_offset(-0.005), "SET_GCODE_OFFSET Z_ADJUST=-0.005 MOVE=1");
        assert_eq!(test_z(TestZ::By(-0.05)), "TESTZ Z=-0.05");
        assert_eq!(test_z(TestZ::BisectUp), "TESTZ Z=+");
        assert_eq!(test_z(TestZ::BisectDown), "TESTZ Z=-");
        assert_eq!(test_z(TestZ::ToTriedAbove), "TESTZ Z=++");
        assert_eq!(test_z(TestZ::ToTriedBelow), "TESTZ Z=--");
        assert_eq!(load_bed_mesh("default").as_deref(), Some("BED_MESH_PROFILE LOAD=default"));
        assert_eq!(load_bed_mesh("my mesh"), None);
        assert_eq!(save_bed_mesh("pei").as_deref(), Some("BED_MESH_PROFILE SAVE=pei"));
        assert_eq!(save_bed_mesh("default"), None);
        assert_eq!(mesh_name_problem("my mesh"), Some(MeshNameProblem::Whitespace));
        assert_eq!(remove_bed_mesh("default").as_deref(), Some("BED_MESH_PROFILE REMOVE=default"));
        assert_eq!(speed_factor(110.0), "M220 S110");
        assert_eq!(speed_factor(0.0), "M220 S1");
        assert_eq!(
            extrude(-10.0, 5.0),
            "SAVE_GCODE_STATE NAME=sailhand_move\nM83\nG1 E-10 F300\nRESTORE_GCODE_STATE NAME=sailhand_move"
        );
    }

    #[test]
    fn an_extruder_is_activated_by_its_one_word_name() {
        assert_eq!(activate_extruder("extruder1").as_deref(), Some("ACTIVATE_EXTRUDER EXTRUDER=extruder1"));
        assert_eq!(activate_extruder(""), None);
        assert_eq!(activate_extruder("extruder 1"), None);
        assert_eq!(extrude_with("extruder1", "my extruder", 5.0, 5.0), None);
    }

    #[test]
    fn a_gear_runs_until_done_by_extrusion_or_alone() {
        assert_eq!(
            force_move("AFC_stepper lane1", 450.0, 5.0),
            "FORCE_MOVE STEPPER=\"AFC_stepper lane1\" DISTANCE=450 VELOCITY=5"
        );
        assert_eq!(force_move("extruder", 100.5, 1.0), "FORCE_MOVE STEPPER=extruder DISTANCE=100.5 VELOCITY=1");
        assert_eq!(extrude_and_wait(450.0, 5.0), format!("{}\nM400", extrude(450.0, 5.0)));
    }

    #[test]
    fn methods_carry_their_parameters() {
        assert_eq!(start_print("a/b.gcode"), Call::with("printer.print.start", json!({ "filename": "a/b.gcode" })));
        assert_eq!(run_gcode("G28"), Call::with("printer.gcode.script", json!({ "script": "G28" })));
        assert_eq!(emergency_stop().method, "printer.emergency_stop");
    }
}
