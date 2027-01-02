//! Parser for the G-code lines the UI sends via `printer.gcode.script`.

use crate::calibration::{CalibrationCommand, TestZ};
use crate::eddy_probe::TapStep;
use crate::layer_pause::LayerPauseCommand;
use std::fmt;

mod afc;
mod afc_calibration;
mod calibration;
mod happy_hare;
mod happy_hare_calibration;
mod heating;
mod macros;
mod motion;
mod respond;
mod setup;
mod toolchanger;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub fn index(self) -> usize {
        self as usize
    }

    pub fn letter(self) -> char {
        match self {
            Axis::X => 'x',
            Axis::Y => 'y',
            Axis::Z => 'z',
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Move {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub z: Option<f64>,
    pub e: Option<f64>,
    /// The feed rate `F` in mm/min, which stays for the moves that follow.
    pub f: Option<f64>,
}

impl Move {
    pub fn linear_axes(&self) -> impl Iterator<Item = (Axis, f64)> + use<> {
        [(Axis::X, self.x), (Axis::Y, self.y), (Axis::Z, self.z)]
            .into_iter()
            .filter_map(|(axis, value)| value.map(|value| (axis, value)))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Home(Vec<Axis>),
    /// `M104`: the extruder of tool `T<n>` (`extruder`, `extruder1`, …), or the active one without `T`.
    SetExtruderTarget {
        tool: Option<usize>,
        target: f64,
    },
    SetBedTarget(f64),
    SetFanSpeed(f64),
    AbsolutePositioning,
    RelativePositioning,
    /// `SAVE_GCODE_STATE` / `RESTORE_GCODE_STATE` with `NAME` (Klipper's default name is `default`); only the
    /// positioning modes are kept here.
    SaveGcodeState(String),
    RestoreGcodeState(String),
    Move(Move),
    /// `SET_KINEMATIC_POSITION` (only with `[force_move] enable_force_move`): the toolhead is where the line says,
    /// without moving, and the listed axes count as homed or not.
    SetKinematicPosition {
        x: Option<f64>,
        y: Option<f64>,
        z: Option<f64>,
        set_homed: Vec<Axis>,
        clear_homed: Vec<Axis>,
    },
    DisableSteppers,
    SetGcodeOffset {
        z: Option<f64>,
        z_adjust: Option<f64>,
    },
    AbsoluteExtrusion,
    RelativeExtrusion,
    SetSpeedFactor(f64),
    SetExtrudeFactor(f64),
    SetPressureAdvance {
        advance: Option<f64>,
        smooth_time: Option<f64>,
    },
    SetVelocityLimit(VelocityLimit),
    SetRetraction(RetractionChange),
    /// Fans, LEDs and effects (`SET_FAN_SPEED`, `SET_LED`, `SET_LED_EFFECT`, `STOP_LED_EFFECTS`, `FAKE_FAN_STALL`).
    Device(DeviceCommand),
    SetHeaterTemperature {
        heater: String,
        target: f64,
    },
    /// `SET_FILAMENT_SENSOR SENSOR=<name> ENABLE=0|1` (`filament_switch_sensor.py`, registered for both sensor kinds
    /// with the name after the kind as the key; `ENABLE` defaults to 1).
    SetFilamentSensor {
        sensor: String,
        enabled: bool,
    },
    /// `FAKE_OVERSHOOT HEATER=<name> DELTA=<°C>`: the reading lies DELTA above the simulated temperature until the
    /// target changes or DELTA=0 is sent (not a Klipper command).
    FakeOvershoot {
        heater: String,
        delta: f64,
    },
    /// `PID_CALIBRATE HEATER=<short name> TARGET=<°C>` (pc l.20-27: both required): heats, swings the target and keeps
    /// the found values for `SAVE_CONFIG`; the reply comes when the run ends.
    PidCalibrate {
        heater: String,
        target: f64,
    },
    /// Empty name: Klipper only lists the excluded objects.
    ExcludeObject {
        name: String,
    },
    SaveConfig,
    QuadGantryLevel,
    Help,
    /// `G4 P<milliseconds>`: waits; the fake answers the script only afterwards, like Klipper.
    Dwell(std::time::Duration),
    /// `M400`: the script is answered only once the queued moves are over (Klipper `toolhead.py` l.569-571).
    WaitForMoves,
    Mmu(MmuCommand),
    /// Tool changer and the macro variable commands.
    Toolchanger(ToolchangerCommand),
    /// AFC's lane commands; a printer without AFC ignores them, as Klipper would not know them.
    Afc(AfcCommand),
    /// Mainsail's layer pause macros.
    LayerPause(LayerPauseCommand),
    /// Probe, bed screws and bed mesh, and the commands within their helpers.
    Calibration(CalibrationCommand),
    /// The commands of the setup helpers for the extruder, resonances and the hardware check.
    Setup(SetupCommand),
    /// `SDCARD_RESET_FILE`: Klipper forgets the file of the print.
    ResetPrintFile,
    /// Ends the running print with an error, like Klipper after a move out of range (`FAKE_PRINT_ERROR`; not in
    /// Klipper).
    FakePrintError,
    /// `FAKE_PRINT_PROGRESS PERCENT=40`: jumps the running or paused print to this share of its time, 100 completes
    /// it (not in Klipper).
    FakePrintProgress {
        percent: usize,
    },
    /// `FAKE_MMU_PAUSE [MSG=1] [BUTTONS=1]`: Happy Hare pauses the print with its pause dialog, maybe with an extra
    /// line and button (not in Happy Hare).
    FakeMmuPause {
        message: bool,
        extra_button: bool,
    },
    /// `M117` and `SET_DISPLAY_TEXT`: sets or (`None`) clears the display message.
    DisplayText(Option<String>),
    /// `RESPOND` and the demo macros: console lines for the session to send (with their prefix).
    Respond(Vec<String>),
    Ignored,
}

/// The commands of the setup helpers; the parameters stay text as written, because Klipper checks them in its own
/// order and the errors quote the line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupCommand {
    /// `SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER= [DISTANCE=]` (mux key `EXTRUDER`, no default).
    ExtruderRotationDistance {
        line: String,
        extruder: Option<String>,
        distance: Option<String>,
    },
    /// `FORCE_MOVE STEPPER= DISTANCE= VELOCITY= [ACCEL=]` (mux key `STEPPER`; only with `enable_force_move`).
    ForceMove {
        line: String,
        stepper: Option<String>,
        distance: Option<String>,
        velocity: Option<String>,
        accel: Option<String>,
    },
    /// `ACCELEROMETER_QUERY [CHIP=]`.
    AccelerometerQuery {
        chip: Option<String>,
    },
    /// `MEASURE_AXES_NOISE [MEAS_TIME=]`.
    MeasureAxesNoise {
        line: String,
        measurement_time: Option<String>,
    },
    /// `SHAPER_CALIBRATE [AXIS=] [CHIPS=] [MAX_SMOOTHING=] [NAME=]`.
    ShaperCalibrate {
        line: String,
        axis: Option<String>,
        chips: Option<String>,
        max_smoothing: Option<String>,
        name: Option<String>,
    },
    /// `SET_STEPPER_ENABLE STEPPER=`; the fake only checks the name.
    StepperEnable {
        stepper: String,
    },
    /// `STEPPER_BUZZ STEPPER=`.
    StepperBuzz {
        line: String,
        stepper: Option<String>,
    },
    /// `QUERY_ENDSTOPS` and its alias `M119`.
    QueryEndstops,
    QueryProbe,
    /// `PROBE_ACCURACY [SAMPLES=]`.
    ProbeAccuracy {
        line: String,
        samples: Option<String>,
    },
    Probe,
    /// `GET_POSITION`.
    GetPosition,
    /// `BLTOUCH_DEBUG [COMMAND=]` and `BLTOUCH_STORE [MODE=]`.
    BltouchDebug {
        command: Option<String>,
    },
    BltouchStore {
        mode: Option<String>,
    },
    BedTiltCalibrate,
    /// `ENDSTOP_PHASE_CALIBRATE [STEPPER=]`.
    EndstopPhaseCalibrate {
        stepper: Option<String>,
    },
    /// `LOAD_CELL_TARE|CALIBRATE|READ|DIAGNOSTIC [LOAD_CELL=]` (mux key `LOAD_CELL`, which may be left out).
    LoadCellTare {
        load_cell: Option<String>,
    },
    LoadCellCalibrate {
        load_cell: Option<String>,
    },
    LoadCellRead {
        load_cell: Option<String>,
    },
    LoadCellDiagnostic {
        load_cell: Option<String>,
    },
    /// `LOAD_CELL_TEST_TAP [TAPS=] [TIMEOUT=]`.
    LoadCellTestTap {
        line: String,
        taps: Option<String>,
        timeout: Option<String>,
    },
    /// `TARE` and `CALIBRATE GRAMS=` of the calibration tool; they exist only while it runs.
    GuidedTare,
    GuidedCalibrate {
        line: String,
        grams: Option<String>,
    },
}

/// Which tool `SELECT_TOOL` means: `T=<number>` or `TOOL=<name>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolSelector {
    Number(usize),
    Name(String),
}

/// `toolchanger.status` of klipper-toolchanger (viesturz `klipper/extras/toolchanger.py`, `STATUS_*`). The plugin also
/// knows `initializing` and `changing`; the fake never rests in them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolchangerState {
    Uninitialized,
    Ready,
    Error,
}

impl ToolchangerState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Uninitialized => "uninitialized",
            Self::Ready => "ready",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ToolchangerCommand {
    SelectTool(ToolSelector),
    UnselectTool,
    /// `INITIALIZE_TOOLCHANGER [RECOVER=1]`; the fake treats both alike.
    Initialize {
        recover: bool,
    },
    /// `FAKE_TOOLCHANGER_STATE STATE=...`: test hook of the fake, not in the plugin.
    FakeState(ToolchangerState),
    ActivateExtruder {
        extruder: String,
    },
    /// `SET_GCODE_VARIABLE`: a macro variable; `None` is `null`.
    SetGcodeVariable {
        macro_name: String,
        variable: String,
        value: serde_json::Value,
    },
    /// `SAVE_VARIABLE`: Klipper's `save_variables`.
    SaveVariable {
        variable: String,
        value: serde_json::Value,
    },
}

/// The commands of AFC (AFC-Klipper-Add-On at 5ea84ea) with their parameters as written; AFC checks them, not the
/// parser. `T<n>` is a [`MmuCommand::ChangeTool`] as for Happy Hare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfcCommand {
    Calibrate(AfcCalibrationRequest),
    /// `AFC_HAPPY_P STEP=`.
    HappyPrinting {
        step: Option<String>,
    },
    /// `AFC_Calibration`.
    CalibrationMenu,
    FakeCalibrationFail,
    /// `CHANGE_TOOL LANE=` (`AFC.py` L2293).
    ChangeTool {
        lane: Option<String>,
    },
    /// `TOOL_LOAD LANE=` (L1427).
    ToolLoad {
        lane: Option<String>,
    },
    /// `TOOL_UNLOAD [LANE=]` (L1828).
    ToolUnload {
        lane: Option<String>,
    },
    /// `LANE_MOVE LANE= DISTANCE= [FORCE=]` (`AFC.py` L1158-1207 at 790e74d).
    LaneMove {
        line: String,
        lane: Option<String>,
        distance: Option<String>,
        force: Option<String>,
    },
    /// `LANE_UNLOAD LANE=` (L1321).
    LaneUnload {
        lane: Option<String>,
    },
    /// `SET_SPOOL_ID LANE= SPOOL_ID=` (`AFC_spool.py` L325).
    SetSpoolId {
        lane: Option<String>,
        spool_id: Option<String>,
    },
    /// `SET_COLOR LANE= COLOR=` (L197).
    SetColor {
        lane: Option<String>,
        color: Option<String>,
    },
    /// `SET_MATERIAL LANE= MATERIAL=` (L261).
    SetMaterial {
        lane: Option<String>,
        material: Option<String>,
    },
    /// `AFC_SET_SPOOL_TEMP LANE= EXTRUDER_TEMP=` (`AFC_spool.py` L120-150, main 2026-11); `BED_TEMP` is not used.
    SetSpoolTemp {
        lane: Option<String>,
        extruder_temp: Option<String>,
    },
    /// `SET_MAP LANE= MAP=` (`AFC_spool.py` L1036-1075).
    SetMap {
        lane: Option<String>,
        map: Option<String>,
    },
    /// `AFC_RESET_MAPPING [RUNOUT=]` (`AFC_spool.py` L138, L1893-1976; renamed from `RESET_AFC_MAPPING`, CHANGELOG.md
    /// 2026-08-15); the fake has no runout lanes, so `RUNOUT` only changes the log line.
    ResetMapping {
        runout: Option<String>,
    },
    /// `PREP` (`AFC_prep.py` L40-41, registered without help text, so it is not in `printer.gcode.help`).
    Prep,
    /// `RESET_FAILURE` (`AFC_error.py` L58, L172-195).
    ResetFailure,
    /// `AFC_QUIET_MODE [ENABLE=] [SPEED=]` (`AFC.py` L937-958 at 5ea84ea); a missing `ENABLE` keeps the state, and the
    /// fake has no speed.
    QuietMode {
        enabled: Option<bool>,
    },
    /// `AFC_LANE_RESET LANE= [DISTANCE=]` (`AFC_functions.py` L3323-3438 at 790e74d); the fake does not move a distance.
    LaneReset {
        lane: Option<String>,
    },
    /// `AFC_UNSELECT_TOOL` (`AFC_Toolchanger.py` L51-52, L153-190); only AFC's tool changer has it.
    UnselectTool,
    /// `FAKE_AFC_ERROR [LANE=]`: test hook of the fake, not in AFC. AFC goes into its error state; with `LANE` as
    /// after a load that stopped between hub and toolhead (the lane's filament past the hub, nothing in the toolhead).
    FakeError {
        lane: Option<String>,
    },
    /// `FAKE_AFC_INSERT LANE=`: test hook of the fake, not in AFC. A user pushes filament into the empty lane `LANE`;
    /// AFC's prep sensor callback loads it (`AFC_lane.py` L1379-1498 `prep_callback`).
    FakeInsert {
        lane: Option<String>,
    },
}

/// `SET_VELOCITY_LIMIT`; every value is optional, as in Klipper.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct VelocityLimit {
    pub velocity: Option<f64>,
    pub accel: Option<f64>,
    pub square_corner_velocity: Option<f64>,
    pub minimum_cruise_ratio: Option<f64>,
}

/// `SET_RETRACTION`; every value is optional, as in Klipper.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RetractionChange {
    pub retract_length: Option<f64>,
    pub retract_speed: Option<f64>,
    pub unretract_extra_length: Option<f64>,
    pub unretract_speed: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DeviceCommand {
    SetFanSpeed {
        fan: String,
        speed: f64,
    },
    /// Colours from 0 to 1 in the order red, green, blue, white; a missing one is 0, as in Klipper.
    SetLed {
        led: String,
        color: [f64; 4],
    },
    SetLedEffect {
        effect: String,
        stop: bool,
    },
    StopLedEffects,
    /// The tachometer of a fan reports 0 rpm, as if the fan were blocked (`FAKE_FAN_STALL FAN= [STALL=0|1]`; not in
    /// Klipper).
    FakeFanStall {
        fan: String,
        stall: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MmuCommand {
    /// `MMU_TEST_MOVE` and `MMU_CALIBRATE_*`.
    Calibration(MmuCalibration),
    Home,
    Select {
        gate: usize,
    },
    ChangeTool {
        tool: usize,
    },
    /// Loads the selected gate; like Happy Hare's `MMU_LOAD` it has no gate parameter.
    Load,
    Unload,
    /// Pulls the filament of a gate out of the MMU; without `gate` the selected one.
    Eject {
        gate: Option<usize>,
        force: bool,
    },
    /// Turns off the motors; the selector loses its home.
    MotorsOff,
    /// `MMU_CHECK_GATE`: one gate, every gate (`ALL=1`) or, without either, the selected one.
    CheckGate {
        gate: Option<usize>,
        all: bool,
    },
    /// `MMU_PRELOAD`: parks filament pushed into a gate; without `gate` the selected one.
    Preload {
        gate: Option<usize>,
    },
    /// `MMU_SERVO POS=`; without a position Happy Hare only reports it.
    Servo {
        position: Option<ServoPosition>,
    },
    /// `MMU_SELECT BYPASS=1` or `MMU_SELECT_BYPASS`: filament fed by hand past the gates.
    SelectBypass,
    /// `MMU_TTG_MAP TOOL= GATE=`: the tool takes its filament from the gate.
    MapTool {
        tool: usize,
        gate: usize,
    },
    /// `MMU_TTG_MAP RESET=1`: every tool back to the gate of its number.
    ResetToolMap,
    /// `MMU_ENDLESS_SPOOL ENABLE= GROUPS=`; a missing parameter keeps the value.
    EndlessSpool {
        enabled: Option<bool>,
        groups: Option<Vec<u32>>,
    },
    /// `MMU_SYNC_FEEDBACK ENABLE=`: the user's switch for sync feedback; a missing parameter keeps the value.
    SyncFeedback {
        enabled: Option<bool>,
    },
    /// `MMU_GATE_MAP GATE= SPOOLID= MATERIAL= COLOR= TEMP=`: the Spoolman spool of a gate (a negative id for none)
    /// and what Happy Hare keeps of its filament; a missing parameter keeps the value.
    GateMap {
        gate: usize,
        spool_id: Option<i64>,
        name: Option<String>,
        material: Option<String>,
        vendor: Option<String>,
        color: Option<String>,
        temperature: Option<i32>,
        /// `WEIGHT=` or `INITIAL_WEIGHT=` was given; the fake keeps no weights but `pull` refuses them.
        weights_given: bool,
    },
    /// `MMU_SPOOLMAN GATE= SPOOLID= REFRESH= SYNC=` (`commands/mmu_spoolman.py`): assigns a spool to a gate in
    /// Spoolman, empties a gate, or reads the spools again.
    Spoolman {
        gate: Option<usize>,
        spool_id: Option<i64>,
        refresh: bool,
        sync: bool,
    },
    /// `MMU_GATE_MAP BYPASS=1 NAME= MATERIAL= VENDOR= COLOR= SPOOLID= TEMP=`: the filament of the selected bypass
    /// (`commands/mmu_gate_map.py` v4.3.0 L90, L156-186); a missing parameter empties the value.
    BypassFilament(BypassFilamentChange),
    /// Not a Happy Hare command: lets a test or the snapshot tool raise the tension that makes tangle prevention
    /// boost the gear current (`FAKE_MMU_TANGLE BOOST=0|1`).
    FakeTangle {
        boosting: bool,
    },
    /// Not a Happy Hare command: holds the filament at a point of its way (`filament_pos`, -1 to 10) and moving in a
    /// direction (-1, 0, 1), for pictures of a load in progress (`FAKE_MMU_FILAMENT POS=3 DIRECTION=1`).
    FakeFilament {
        position: i32,
        direction: i32,
    },
}

/// The parameters of `MMU_GATE_MAP BYPASS=1`, as given.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BypassFilamentChange {
    pub name: Option<String>,
    pub material: Option<String>,
    pub vendor: Option<String>,
    pub color: Option<String>,
    pub spool_id: Option<i64>,
    pub temperature: Option<i32>,
}

/// Positions of `MMU_SERVO POS=` (`mmu_linear_servo_selector.py`); `off` only cuts the power of the servo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServoPosition {
    Up,
    Down,
    Move,
    Off,
}

impl ServoPosition {
    fn parse(text: &str) -> Result<Self, CommandError> {
        match text.to_ascii_lowercase().as_str() {
            "up" => Ok(Self::Up),
            "down" => Ok(Self::Down),
            "move" => Ok(Self::Move),
            "off" => Ok(Self::Off),
            _ => Err(CommandError::new(format!("Invalid POS {text}"))),
        }
    }
}

impl MmuCommand {
    pub fn gcode_name(&self) -> &'static str {
        match self {
            MmuCommand::Home => "MMU_HOME",
            MmuCommand::Calibration(calibration) => match calibration.kind {
                MmuCalibrationKind::TestMove { .. } => "MMU_TEST_MOVE",
                MmuCalibrationKind::Gear { .. } => "MMU_CALIBRATE_GEAR",
                MmuCalibrationKind::Encoder { .. } => "MMU_CALIBRATE_ENCODER",
                MmuCalibrationKind::Gate { .. } => "MMU_CALIBRATE_GATE",
                MmuCalibrationKind::Bowden { .. } => "MMU_CALIBRATE_BOWDEN",
            },
            MmuCommand::Select { .. } => "MMU_SELECT",
            MmuCommand::ChangeTool { .. } => "MMU_CHANGE_TOOL",
            MmuCommand::Load => "MMU_LOAD",
            MmuCommand::Unload => "MMU_UNLOAD",
            MmuCommand::Eject { .. } => "MMU_EJECT",
            MmuCommand::MotorsOff => "MMU_MOTORS_OFF",
            MmuCommand::CheckGate { .. } => "MMU_CHECK_GATE",
            MmuCommand::Preload { .. } => "MMU_PRELOAD",
            MmuCommand::Servo { .. } => "MMU_SERVO",
            MmuCommand::GateMap { .. } | MmuCommand::BypassFilament(_) => "MMU_GATE_MAP",
            MmuCommand::Spoolman { .. } => "MMU_SPOOLMAN",
            MmuCommand::SelectBypass => "MMU_SELECT_BYPASS",
            MmuCommand::MapTool { .. } | MmuCommand::ResetToolMap => "MMU_TTG_MAP",
            MmuCommand::EndlessSpool { .. } => "MMU_ENDLESS_SPOOL",
            MmuCommand::SyncFeedback { .. } => "MMU_SYNC_FEEDBACK",
            MmuCommand::FakeTangle { .. } => "FAKE_MMU_TANGLE",
            MmuCommand::FakeFilament { .. } => "FAKE_MMU_FILAMENT",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandError(String);

impl CommandError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    pub fn message(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for CommandError {}

pub use afc_calibration::AfcCalibrationRequest;
pub use happy_hare_calibration::{MmuCalibration, MmuCalibrationKind};
pub(crate) use respond::{DEMO_BED_CLEAR_PROMPT, DEMO_BUTTONS_PROMPT, DEMO_HEAT_SOAK, DEMO_HEAT_SOAK_BODY};
pub(crate) use setup::{Bound, float_param, int_param};

pub fn parse_script(script: &str) -> Result<Vec<Command>, CommandError> {
    script.lines().flat_map(respond::expand_demo_macro).filter_map(significant_part).map(parse_line).collect()
}

fn significant_part(line: &str) -> Option<&str> {
    let code = line.split(';').next().unwrap_or_default().trim();
    (!code.is_empty()).then_some(code)
}

fn parse_line(line: &str) -> Result<Command, CommandError> {
    let mut words = line.split_whitespace();
    let name = words.next().unwrap_or_default().to_ascii_uppercase();
    let args: Vec<&str> = words.collect();
    if let Some(command) = parse_display_text(line, &name) {
        return Ok(command);
    }
    if let Some(command) = respond::parse(line, &name, &args)? {
        return Ok(command);
    }
    if let Some(command) = motion::parse_with_line(line, &name, &args)? {
        return Ok(command);
    }
    if let Some(command) = calibration::parse_with_line(line, &name, &args)? {
        return Ok(command);
    }
    if let Some(command) = setup::parse(line, &name, &args) {
        return Ok(command);
    }
    if let Some(command) = happy_hare_calibration::parse(line, &name, &args) {
        return Ok(command);
    }
    if let Some(command) = afc::parse_with_line(line, &name, &args) {
        return Ok(command);
    }
    if let Some(command) = afc_calibration::parse(line, &name, &args) {
        return Ok(command);
    }

    let groups = [
        motion::parse,
        heating::parse,
        macros::parse,
        calibration::parse,
        happy_hare::parse,
        toolchanger::parse,
        afc::parse,
    ];
    for parse in groups {
        if let Some(command) = parse(&name, &args)? {
            return Ok(command);
        }
    }
    Ok(Command::Ignored)
}

/// `display_status.py`: `M117` takes the raw rest of the line (`get_raw_command_parameters() or None`),
/// `SET_DISPLAY_TEXT` the parameter `MSG` (`gcmd.get("MSG", None)`); a quoted value keeps its inner spaces.
fn parse_display_text(line: &str, name: &str) -> Option<Command> {
    let rest = line.split_once(char::is_whitespace).map_or("", |(_, rest)| rest.trim());
    let message = match name {
        "M117" => Some(rest).filter(|text| !text.is_empty()),
        "SET_DISPLAY_TEXT" => {
            let start = rest.to_ascii_uppercase().find("MSG=");
            let value = start.map(|start| &rest[start + "MSG=".len()..]);
            value.map(|value| match value.strip_prefix('"') {
                Some(quoted) => quoted.split('"').next().unwrap_or_default(),
                None => value.split_whitespace().next().unwrap_or_default(),
            })
        }
        _ => return None,
    };
    Some(Command::DisplayText(message.map(str::to_owned)))
}

fn letter_value(args: &[&str], letter: char) -> Result<Option<f64>, CommandError> {
    args.iter()
        .find(|arg| arg.chars().next().map(|first| first.to_ascii_uppercase()) == Some(letter))
        // The first character is an ASCII letter and therefore exactly one byte long.
        .map(|arg| parse_number(&arg[1..]))
        .transpose()
}

fn named_value(args: &[&str], name: &str) -> Result<Option<f64>, CommandError> {
    named(args, name).map(parse_number).transpose()
}

/// The value of `NAME=value`; Klipper takes the parameter name in any case.
fn named<'a>(args: &[&'a str], name: &str) -> Option<&'a str> {
    args.iter()
        .filter_map(|arg| arg.split_once('='))
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value)
}

fn required_text(args: &[&str], name: &str) -> Result<String, CommandError> {
    named_text(args, name).ok_or_else(|| CommandError::new(format!("Missing parameter {name}")))
}

fn named_text(args: &[&str], name: &str) -> Option<String> {
    named(args, name).map(str::to_owned)
}

fn required_index(args: &[&str], name: &str) -> Result<usize, CommandError> {
    named_index(args, name)?.ok_or_else(|| CommandError::new(format!("Missing parameter {name}")))
}

fn named_index(args: &[&str], name: &str) -> Result<Option<usize>, CommandError> {
    named_value(args, name)?
        .map(|value| {
            if value >= 0.0 && value.fract() == 0.0 {
                Ok(value as usize)
            } else {
                Err(CommandError::new(format!("Parameter {name} must be a non-negative integer")))
            }
        })
        .transpose()
}

fn parse_number(text: &str) -> Result<f64, CommandError> {
    text.parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .ok_or_else(|| CommandError::new(format!("Unable to parse number '{text}'")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_relative_extrusion_script() {
        let commands = parse_script("G91\nG1 E10 F180").unwrap();

        assert_eq!(
            commands,
            vec![
                Command::RelativePositioning,
                Command::Move(Move { e: Some(10.0), f: Some(180.0), ..Move::default() })
            ]
        );
    }

    #[test]
    fn parses_mainsails_layer_pause_macros() {
        let commands =
            parse_script("SET_PAUSE_NEXT_LAYER\nSET_PAUSE_NEXT_LAYER ENABLE=0\nSET_PAUSE_AT_LAYER ENABLE=1 LAYER=42")
                .unwrap();

        assert_eq!(
            commands,
            vec![
                Command::LayerPause(LayerPauseCommand::NextLayer { enable: true }),
                Command::LayerPause(LayerPauseCommand::NextLayer { enable: false }),
                Command::LayerPause(LayerPauseCommand::AtLayer { enable: Some(true), layer: Some(42) }),
            ]
        );
    }

    #[test]
    fn parses_calibration_commands() {
        let commands =
            parse_script("TESTZ Z=-0.05\nTESTZ Z=++\nBED_MESH_PROFILE LOAD=hot\nBED_MESH_PROFILE SAVE=hot").unwrap();

        assert_eq!(
            commands,
            vec![
                Command::Calibration(CalibrationCommand::TestZ(TestZ::By(-0.05))),
                Command::Calibration(CalibrationCommand::TestZ(TestZ::Up { half: false })),
                Command::Calibration(CalibrationCommand::BedMeshLoad { profile: "hot".into() }),
                Command::Calibration(CalibrationCommand::BedMeshSave { profile: "hot".into() }),
            ]
        );
        assert!(parse_script("TESTZ Z=up").is_err());
    }

    #[test]
    fn parses_the_drift_and_first_setup_commands() {
        let commands = parse_script(
            "TEMPERATURE_PROBE_CALIBRATE PROBE=eddy TARGET=60\nTEMPERATURE_PROBE_NEXT\nTEMPERATURE_PROBE_COMPLETE\n\
             PROBE_EDDY_CURRENT_CALIBRATE CHIP=eddy MANUAL_METHOD=tap\nSET_STEPPER_ENABLE STEPPER=stepper_z\n\
             SET_KINEMATIC_POSITION Z=25",
        )
        .unwrap();
        assert_eq!(
            commands[0],
            Command::Calibration(CalibrationCommand::DriftCalibrate {
                line: "TEMPERATURE_PROBE_CALIBRATE PROBE=eddy TARGET=60".into(),
                probe: Some("eddy".into()),
                target: Some("60".into()),
                step: None,
            })
        );
        assert_eq!(commands[1], Command::Calibration(CalibrationCommand::DriftNext));
        assert_eq!(commands[2], Command::Calibration(CalibrationCommand::DriftComplete));
        assert_eq!(
            commands[3],
            Command::Calibration(CalibrationCommand::EddyCalibrate { chip: "eddy".into(), method: Some("tap".into()) })
        );
        assert_eq!(commands[4], Command::Setup(SetupCommand::StepperEnable { stepper: "stepper_z".into() }));
        assert_eq!(
            commands[5],
            Command::SetKinematicPosition {
                x: None,
                y: None,
                z: Some(25.0),
                set_homed: vec![Axis::X, Axis::Y, Axis::Z],
                clear_homed: vec![],
            }
        );
        assert!(parse_script("SET_STEPPER_ENABLE").is_err());
    }

    #[test]
    fn parses_the_eddy_setup_commands() {
        let commands = parse_script(
            "LDC_CALIBRATE_DRIVE_CURRENT CHIP=eddy\nPROBE_EDDY_CURRENT_CALIBRATE CHIP=eddy\nPROBE_EDDY_CURRENT_TAP_CALIBRATE TAP=verify",
        )
        .unwrap();
        assert_eq!(
            commands,
            vec![
                Command::Calibration(CalibrationCommand::EddyDriveCurrent { chip: "eddy".into() }),
                Command::Calibration(CalibrationCommand::EddyCalibrate { chip: "eddy".into(), method: None }),
                Command::Calibration(CalibrationCommand::EddyTap(TapStep::Verify)),
            ]
        );
        assert!(parse_script("LDC_CALIBRATE_DRIVE_CURRENT").is_err());
        assert!(parse_script("PROBE_EDDY_CURRENT_TAP_CALIBRATE TAP=fast").is_err());
    }

    #[test]
    fn parses_tuning_commands() {
        let commands =
            parse_script("M220 S110\nM221 S95\nSET_PRESSURE_ADVANCE ADVANCE=0.05\nM83\nSET_HEATER_TEMPERATURE HEATER=chamber TARGET=40")
                .unwrap();

        assert_eq!(
            commands,
            vec![
                Command::SetSpeedFactor(1.1),
                Command::SetExtrudeFactor(0.95),
                Command::SetPressureAdvance { advance: Some(0.05), smooth_time: None },
                Command::RelativeExtrusion,
                Command::SetHeaterTemperature { heater: "chamber".to_owned(), target: 40.0 },
            ]
        );
    }

    #[test]
    fn parses_homing_with_and_without_axes() {
        assert_eq!(parse_script("G28 X Y").unwrap(), vec![Command::Home(vec![Axis::X, Axis::Y])]);
        assert_eq!(parse_script("G28").unwrap(), vec![Command::Home(vec![])]);
    }

    #[test]
    fn ignores_comments_and_blank_lines() {
        let commands = parse_script("; nur Kommentar\n\nM104 S200 ; Duese\n").unwrap();

        assert_eq!(commands, vec![Command::SetExtruderTarget { tool: None, target: 200.0 }]);
    }

    #[test]
    fn scales_fan_speed_to_fraction() {
        assert_eq!(parse_script("M106 S255").unwrap(), vec![Command::SetFanSpeed(1.0)]);
        assert_eq!(parse_script("M107").unwrap(), vec![Command::SetFanSpeed(0.0)]);
    }

    #[test]
    fn parses_named_gcode_offset_arguments() {
        let commands = parse_script("SET_GCODE_OFFSET Z_ADJUST=-0.05 MOVE=1").unwrap();

        assert_eq!(commands, vec![Command::SetGcodeOffset { z: None, z_adjust: Some(-0.05) }]);
    }

    #[test]
    fn a_gate_map_for_the_bypass_needs_no_gate() {
        let commands =
            parse_script("MMU_GATE_MAP BYPASS=1 NAME=Orange MATERIAL=petg COLOR=ff8000 SPOOLID=7 TEMP=240").unwrap();

        assert_eq!(
            commands,
            vec![Command::Mmu(MmuCommand::BypassFilament(BypassFilamentChange {
                name: Some("Orange".into()),
                material: Some("petg".into()),
                vendor: None,
                color: Some("ff8000".into()),
                spool_id: Some(7),
                temperature: Some(240),
            }))]
        );
    }

    #[test]
    fn parses_happy_hare_commands() {
        let commands =
            parse_script("MMU_HOME\nMMU_GATE_MAP GATE=1 SPOOLID=8\nMMU_GATE_MAP GATE=2 SPOOLID=-1\nMMU_SELECT GATE=2\nMMU_CHANGE_TOOL TOOL=1\nT3\nMMU_LOAD\nMMU_UNLOAD")
                .unwrap();

        assert_eq!(
            commands,
            vec![
                Command::Mmu(MmuCommand::Home),
                Command::Mmu(MmuCommand::GateMap {
                    gate: 1,
                    spool_id: Some(8),
                    material: None,
                    color: None,
                    temperature: None,
                    name: None,
                    vendor: None,
                    weights_given: false,
                }),
                Command::Mmu(MmuCommand::GateMap {
                    gate: 2,
                    spool_id: Some(-1),
                    material: None,
                    color: None,
                    temperature: None,
                    name: None,
                    vendor: None,
                    weights_given: false,
                }),
                Command::Mmu(MmuCommand::Select { gate: 2 }),
                Command::Mmu(MmuCommand::ChangeTool { tool: 1 }),
                Command::Mmu(MmuCommand::ChangeTool { tool: 3 }),
                Command::Mmu(MmuCommand::Load),
                Command::Mmu(MmuCommand::Unload),
            ]
        );
    }

    #[test]
    fn parses_bypass_tool_map_and_endless_spool() {
        let commands = parse_script(
            "MMU_SELECT BYPASS=1\nMMU_SELECT_BYPASS\nMMU_TTG_MAP TOOL=3 GATE=1\nMMU_TTG_MAP RESET=1\nMMU_TTG_MAP\nMMU_ENDLESS_SPOOL ENABLE=1 GROUPS=0,0,1",
        )
        .unwrap();

        assert_eq!(
            commands,
            vec![
                Command::Mmu(MmuCommand::SelectBypass),
                Command::Mmu(MmuCommand::SelectBypass),
                Command::Mmu(MmuCommand::MapTool { tool: 3, gate: 1 }),
                Command::Mmu(MmuCommand::ResetToolMap),
                Command::Ignored,
                Command::Mmu(MmuCommand::EndlessSpool { enabled: Some(true), groups: Some(vec![0, 0, 1]) }),
            ]
        );
        assert!(parse_script("MMU_ENDLESS_SPOOL GROUPS=0,-1").is_err());
    }

    #[test]
    fn parses_mmu_sync_feedback() {
        assert_eq!(
            parse_script("MMU_SYNC_FEEDBACK ENABLE=0\nMMU_SYNC_FEEDBACK ENABLE=1\nMMU_SYNC_FEEDBACK").unwrap(),
            vec![
                Command::Mmu(MmuCommand::SyncFeedback { enabled: Some(false) }),
                Command::Mmu(MmuCommand::SyncFeedback { enabled: Some(true) }),
                Command::Mmu(MmuCommand::SyncFeedback { enabled: None }),
            ]
        );
    }

    #[test]
    fn parses_the_service_commands_of_happy_hare() {
        let commands = parse_script(
            "MMU_MOTORS_OFF\nMMU_CHECK_GATE\nMMU_CHECK_GATE GATE=3\nMMU_CHECK_GATE ALL=1\nMMU_PRELOAD GATE=2\nMMU_SERVO POS=down\nMMU_SERVO",
        )
        .unwrap();

        assert_eq!(
            commands,
            vec![
                Command::Mmu(MmuCommand::MotorsOff),
                Command::Mmu(MmuCommand::CheckGate { gate: None, all: false }),
                Command::Mmu(MmuCommand::CheckGate { gate: Some(3), all: false }),
                Command::Mmu(MmuCommand::CheckGate { gate: None, all: true }),
                Command::Mmu(MmuCommand::Preload { gate: Some(2) }),
                Command::Mmu(MmuCommand::Servo { position: Some(ServoPosition::Down) }),
                Command::Mmu(MmuCommand::Servo { position: None }),
            ]
        );
        assert_eq!(parse_script("MMU_SERVO POS=sideways").unwrap_err().message(), "Invalid POS sideways");
    }

    #[test]
    fn the_gate_map_takes_material_colour_and_temperature_like_happy_hare() {
        assert_eq!(
            parse_script("MMU_GATE_MAP GATE=1 MATERIAL=petg COLOR=FF8000 TEMP=235").unwrap(),
            vec![Command::Mmu(MmuCommand::GateMap {
                gate: 1,
                spool_id: None,
                material: Some("PETG".into()),
                color: Some("ff8000".into()),
                temperature: Some(235),
                name: None,
                vendor: None,
                weights_given: false,
            })]
        );
    }

    #[test]
    fn the_spoolman_command_takes_gate_spool_refresh_and_sync() {
        assert_eq!(
            parse_script("MMU_SPOOLMAN GATE=1 SPOOLID=4\nMMU_SPOOLMAN REFRESH=1\nMMU_SPOOLMAN SYNC=1 GATE=2").unwrap(),
            vec![
                Command::Mmu(MmuCommand::Spoolman { gate: Some(1), spool_id: Some(4), refresh: false, sync: false }),
                Command::Mmu(MmuCommand::Spoolman { gate: None, spool_id: None, refresh: true, sync: false }),
                Command::Mmu(MmuCommand::Spoolman { gate: Some(2), spool_id: None, refresh: false, sync: true }),
            ]
        );
    }

    #[test]
    fn the_gate_map_reports_the_parameters_that_spoolman_owns() {
        assert_eq!(
            parse_script("MMU_GATE_MAP GATE=1 NAME=Test VENDOR=Acme WEIGHT=500").unwrap(),
            vec![Command::Mmu(MmuCommand::GateMap {
                gate: 1,
                spool_id: None,
                name: Some("Test".into()),
                material: None,
                vendor: Some("Acme".into()),
                color: None,
                temperature: None,
                weights_given: true,
            })]
        );
    }

    #[test]
    fn happy_hare_commands_validate_their_parameters() {
        assert_eq!(
            parse_script("MMU_EJECT\nMMU_EJECT GATE=2 FORCE=1").unwrap(),
            vec![
                Command::Mmu(MmuCommand::Eject { gate: None, force: false }),
                Command::Mmu(MmuCommand::Eject { gate: Some(2), force: true }),
            ]
        );
        assert_eq!(parse_script("MMU_SELECT").unwrap_err().message(), "Missing parameter GATE");
        assert!(parse_script("MMU_SELECT GATE=1.5").is_err());
        assert!(parse_script("MMU_SELECT GATE=-1").is_err());
    }

    #[test]
    fn only_digits_after_t_make_a_tool_change() {
        assert_eq!(parse_script("TURN_OFF_HEATERS").unwrap(), vec![Command::Ignored]);
    }

    #[test]
    fn parses_help() {
        assert_eq!(parse_script("help").unwrap(), vec![Command::Help]);
    }

    #[test]
    fn dwell_waits_the_given_milliseconds() {
        assert_eq!(parse_script("G4 P1500").unwrap(), vec![Command::Dwell(std::time::Duration::from_millis(1500))]);
    }

    #[test]
    fn unknown_commands_are_ignored() {
        assert_eq!(parse_script("G999 Hallo").unwrap(), vec![Command::Ignored]);
    }

    #[test]
    fn m117_takes_the_raw_rest_and_empty_clears() {
        let text = |text: &str| vec![Command::DisplayText(Some(text.to_owned()))];
        assert_eq!(parse_script("M117 Hello  Big World").unwrap(), text("Hello  Big World"));
        assert_eq!(parse_script("m117 Part 2 of 3: lid").unwrap(), text("Part 2 of 3: lid"));
        assert_eq!(parse_script("M117").unwrap(), vec![Command::DisplayText(None)]);
    }

    #[test]
    fn set_display_text_takes_msg_and_none_clears() {
        let text = |text: &str| vec![Command::DisplayText(Some(text.to_owned()))];
        assert_eq!(parse_script("SET_DISPLAY_TEXT MSG=Hello").unwrap(), text("Hello"));
        assert_eq!(parse_script("SET_DISPLAY_TEXT MSG=\"Hello world\"").unwrap(), text("Hello world"));
        assert_eq!(parse_script("SET_DISPLAY_TEXT").unwrap(), vec![Command::DisplayText(None)]);
    }

    #[test]
    fn parses_the_switch_of_a_filament_sensor() {
        let sensor = |sensor: &str, enabled| Command::SetFilamentSensor { sensor: sensor.into(), enabled };

        assert_eq!(parse_script("SET_FILAMENT_SENSOR SENSOR=runout ENABLE=0").unwrap(), vec![sensor("runout", false)]);
        assert_eq!(parse_script("set_filament_sensor sensor=mmu_entry_0").unwrap(), vec![sensor("mmu_entry_0", true)]);
        assert!(parse_script("SET_FILAMENT_SENSOR ENABLE=1").is_err());
    }

    #[test]
    fn rejects_unparsable_numbers() {
        let error = parse_script("G1 Xabc").unwrap_err();

        assert_eq!(error.message(), "Unable to parse number 'abc'");
    }

    #[test]
    fn parses_device_and_limit_commands() {
        let commands = parse_script(
            "SET_FAN_SPEED FAN=nevermore SPEED=0.4\nSET_LED LED=chamber WHITE=1 SYNC=0\nSET_LED_EFFECT EFFECT=rainbow STOP=1\n\
             SET_VELOCITY_LIMIT ACCEL=4000\nSET_RETRACTION RETRACT_LENGTH=0.6\nSET_PRESSURE_ADVANCE SMOOTH_TIME=0.03",
        )
        .unwrap();

        assert_eq!(
            commands,
            vec![
                Command::Device(DeviceCommand::SetFanSpeed { fan: "nevermore".into(), speed: 0.4 }),
                Command::Device(DeviceCommand::SetLed { led: "chamber".into(), color: [0.0, 0.0, 0.0, 1.0] }),
                Command::Device(DeviceCommand::SetLedEffect { effect: "rainbow".into(), stop: true }),
                Command::SetVelocityLimit(VelocityLimit { accel: Some(4000.0), ..VelocityLimit::default() }),
                Command::SetRetraction(RetractionChange { retract_length: Some(0.6), ..RetractionChange::default() }),
                Command::SetPressureAdvance { advance: None, smooth_time: Some(0.03) },
            ]
        );
        assert!(parse_script("SET_FAN_SPEED FAN=nevermore").is_err());
    }
}
