//! Operator commands for the printer: intents resolved by what the printer has, and which source carries out each
//! concrete command. What a source is told (G-code, Moonraker methods) is known by the source itself.

mod error;
mod resolve;
#[cfg(test)]
mod tests;

pub use error::CommandError;

use crate::domain::machine_tree::LaneId;
use crate::moonraker::Call;
use crate::sources::happy_hare::commands as mmu;
use crate::sources::klipper::commands::{self as klipper, run_gcode};
use crate::sources::klipper::moves::PlannedMove;
use crate::sources::klipper::tuning::TuningKey;
use crate::sources::klipper::{Axis, CentreOf, EddyTap, TestZ};
use crate::sources::moonraker_server::wled::{self, StripAction};
use crate::sources::moonraker_server::{files, machine, power, update_manager};
use crate::sources::{PrinterStatus, led_effect, spoolman, toolchanger};

/// What a setup script does to the machine, and so what a print refuses ([`Command::refusal_during_print`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupEffect {
    /// Moves or probes: refused for the whole print, pause included.
    Moves,
    /// Moves only the extruder: refused while the print moves, allowed in a pause.
    Extrudes,
    /// Heats, holds the toolhead (a tuning run, a sensor query) or changes how a print goes on: refused while a print
    /// runs, pause included.
    Heats,
    /// Only asks or sets a value Klipper takes at once.
    Quiet,
}

/// What a command would do to a running print; decides when it is refused ([`Command::refusal_during_print`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrintEffect {
    /// Always allowed.
    Nothing,
    /// Refused while the print moves the machine, allowed in a pause.
    Moves,
    /// Refused for the whole print, pause included.
    LosesPosition,
    MovesAndLosesPosition,
    /// Ends or blocks the print: refused for the whole print, pause included.
    Interrupts,
}

/// A command triggered by a person. The UI only knows this level, not G-code or JSON-RPC.
///
/// Some commands state an intent (`Jog`, `MoveTo`, `Drive`, `Level`, `ApplyPreset`, `CoolDown`, `StepHeater`, `ApplyZOffset`, `LoadFilament`,
/// `UnloadFilament`, the layer pauses, `CalibrateZ`, `SetGateFilament`, `SetEndlessSpoolGroup` and the commands within a calibration mode); [`Command::resolve`] turns them into the commands this printer needs. Only those reach
/// [`Command::to_call`].
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    // Print job
    StartPrint {
        filename: String,
    },
    /// Deletes a G-code file; `path` as in the file list. Moonraker refuses the file that is being printed.
    DeleteFile {
        path: String,
    },
    PausePrint,
    ResumePrint,
    CancelPrint,
    /// Takes an ended print off the printer: Klipper goes back to standby without a file. Refused while one runs.
    ClearPrint,
    /// Plans a pause when the print reaches `layer` with Mainsail's macros, see
    /// [`crate::domain::pause::layer_pause_offer`].
    PauseAtLayer {
        layer: u32,
    },
    /// Takes back a pause planned at a layer, wherever it was planned.
    ClearLayerPause,
    // Motion
    Home {
        x: bool,
        y: bool,
        z: bool,
    },
    /// A step of the buttons; kept inside the axis range, built on steps not yet reported back.
    Jog {
        axis: Axis,
        distance: f64,
    },
    /// A typed position of one axis: X and Y where the toolhead stands (the configured axis range), Z as the G-code
    /// height, see [`entry_position`](crate::sources::klipper::moves::entry_position).
    MoveTo {
        axis: Axis,
        position: f64,
    },
    /// One segment of the live pad, see [`drive`](crate::sources::klipper::moves::drive): `deflection` per axis X,
    /// Y, Z from -1 to 1, `max_speed` in mm/s.
    Drive {
        deflection: [f64; 3],
        max_speed: f64,
    },
    /// What `Jog`, `MoveTo` and `Drive` become: a move planned in both of Klipper's coordinates.
    Move {
        planned: PlannedMove,
    },
    DisableMotors,
    /// Levels with what the printer has: quad gantry level, else Z tilt.
    Level,
    QuadGantryLevel,
    ZTiltAdjust,
    // Temperatures and fans
    SetHeaterTarget {
        heater: String,
        target: f64,
    },
    /// Raises or lowers the target by `step` (with sign) from the target shown now, see [`crate::sources::klipper::Heater::stepped_target`].
    StepHeater {
        heater: String,
        step: f64,
    },
    /// Heats the nozzle and, if there is one, the bed.
    ApplyPreset {
        extruder: f64,
        bed: f64,
    },
    /// Switches every heater off.
    CoolDown,
    /// `PID_CALIBRATE` of a heater at `target` °C: Klipper heats and takes no other command for minutes; the
    /// result waits for `SaveConfig` ([`crate::domain::pid_tuning`]). Refused during a print.
    PidCalibrate {
        heater: String,
        target: f64,
    },
    /// `speed` from 0 to 1; only part and generic fans can be set, Klipper drives the others.
    SetFanSpeed {
        fan: String,
        speed: f64,
    },
    /// Light at `level` (0 to 1, 0 is off): on a Klipper LED white light, with the white channel if the LED has one,
    /// else all colours; on a WLED strip its brightness.
    SetLight {
        led: String,
        level: f64,
    },
    /// Switches a light on or off: the main light the UI chose (see [`light::main_light`]).
    ToggleLight {
        light: String,
    },
    /// Colour channels from 0 to 1 (`SET_LED`).
    SetLed {
        led: String,
        red: f64,
        green: f64,
        blue: f64,
        white: f64,
    },
    /// Starts or stops an effect of the led_effect plugin.
    SetLedEffect {
        effect: String,
        on: bool,
    },
    // Tuning
    AdjustZOffset {
        delta: f64,
    },
    ResetZOffset,
    /// Applies the babystep offset to the probe if there is one, else to the endstop (followed by `SaveConfig`).
    ApplyZOffset,
    ApplyZOffsetToProbe,
    ApplyZOffsetToEndstop,
    /// To `tap_z_offset` of an Eddy probe, for its `tap` probes.
    ApplyZOffsetToTap,
    SetSpeedFactor {
        percent: f64,
    },
    /// Sets a motion or extrusion value until the next restart.
    SetTuning {
        key: TuningKey,
        value: f64,
    },
    /// One step up (`direction` 1) or down (-1) from the current value.
    StepTuning {
        key: TuningKey,
        direction: f64,
    },
    /// Back to the configured value.
    ResetTuning {
        key: TuningKey,
    },
    SaveConfig,
    // Calibration
    CalibrateBedMesh,
    LoadBedMesh {
        profile: String,
    },
    ClearBedMesh,
    /// Saves the active mesh as a profile for this session.
    SaveBedMesh {
        profile: String,
    },
    RemoveBedMesh {
        profile: String,
    },
    /// Measures each bed screw with the probe; the result tells how far to turn them.
    CalculateScrewsTilt,
    /// Paper test at each bed screw; Klipper waits in its `bed_screws` mode.
    AdjustBedScrews,
    /// Paper test for the Z height: of the probe if there is one, else of the Z endstop (followed by `SaveConfig`).
    CalibrateZ,
    ProbeCalibrate,
    ZEndstopCalibrate,
    /// Measures the drive current of the Eddy probe's sensor (`reg_drive_current`); followed by `SaveConfig`.
    CalibrateEddyDriveCurrent,
    /// `PROBE_EDDY_CURRENT_CALIBRATE`: Klipper waits in `manual_probe` for the paper test, then measures (`calibrate`).
    /// Eddy has no `PROBE_CALIBRATE`, so [`Command::CalibrateZ`] resolves to this.
    EddyCalibrate {
        chip: String,
    },
    EddyDriveCurrent {
        chip: String,
    },
    /// Moves X and Y so that the nozzle, or the sensor of the Eddy probe, is over the middle of the bed.
    MoveToBedCentre {
        over: CentreOf,
    },
    /// One step of the tap calibration; `Verify` sets `tap_threshold`.
    EddyTapCalibrate {
        step: EddyTap,
    },
    /// Within `manual_probe`; dropped if Klipper is not waiting there, since it knows the command only then.
    TestZ {
        step: TestZ,
    },
    /// Ends the waiting mode with the current height or screw; dropped if none waits.
    AcceptCalibration,
    /// Within `bed_screws`: the screw had to be turned, the round starts over.
    ScrewAdjusted,
    /// Leaves the waiting mode without a result; dropped if none waits.
    AbortCalibration,
    // Extruder
    Extrude {
        length: f64,
        speed: f64,
    },
    /// [`Command::Extrude`] with the extruder of a docked head of viesturz's tool changer or KTC-easy; the head stays
    /// in its dock (see [`crate::domain::heads::docked_extrude`]). `head` is the section name
    /// ([`HeadRow::name`](crate::domain::heads::HeadRow::name)).
    ExtrudeDockedHead {
        head: String,
        length: f64,
        speed: f64,
    },
    /// Makes `extruder` the one Klipper moves (`ACTIVATE_EXTRUDER`), as after a docked extrusion that failed halfway
    /// ([`crate::domain::heads::ChangerNote::ExtruderMismatch`]).
    ActivateExtruder {
        extruder: String,
    },
    /// Loads or unloads with what the printer has: Happy Hare, else the macros `LOAD_FILAMENT`/`UNLOAD_FILAMENT`.
    LoadFilament,
    UnloadFilament,
    // Free-form commands
    RunMacro {
        name: String,
    },
    /// A blank script is ignored.
    RunGcode {
        script: String,
    },
    /// A script of a setup step (Actions › Setup): its responses are kept like a macro run's, and `effect` says
    /// what a print refuses.
    SetupScript {
        script: String,
        effect: SetupEffect,
    },
    /// Skips an object of the running print (Klipper `exclude_object`).
    ExcludeObject {
        name: String,
    },
    /// Switches a filament sensor on or off; `sensor` is its Klipper object (`filament_switch_sensor runout`).
    SetFilamentSensor {
        sensor: String,
        enabled: bool,
    },
    // Happy Hare. `MMU_LOAD` and `MMU_UNLOAD` act on the selected gate; they have no gate parameter.
    MmuSelectGate {
        gate: usize,
    },
    MmuLoad,
    /// Selects a gate and loads it.
    MmuLoadGate {
        gate: usize,
    },
    MmuUnload,
    /// Ejects the filament of a gate completely; without `gate` the selected one.
    MmuEject {
        gate: Option<usize>,
    },
    MmuHome,
    MmuRecover,
    MmuUnlock,
    MmuMotorsOff,
    MmuCheckGates {
        gates: mmu::Gates,
    },
    /// Grabs filament pushed into a gate and parks it there.
    MmuPreload {
        gate: usize,
    },
    MmuServo {
        position: mmu::ServoCommand,
    },
    /// Picks up the head with this name (`SELECT_TOOL`) on a tool changer.
    PickUpHead {
        head: String,
    },
    /// The printer's own `T<n>`: whatever its macros do to make the tool the one in use (head change, gate, load).
    RunTool {
        tool: usize,
    },
    /// Parks the mounted head with the command of its changer (`UNSELECT_TOOL`, AFC `AFC_UNSELECT_TOOL`).
    DropHead,
    /// Initialises the tool changer; `recover` also restores the position after an error.
    InitializeToolchanger {
        recover: bool,
    },
    /// Selects the bypass for filament fed by hand past the gates.
    MmuSelectBypass,
    /// Selects the bypass and loads the filament fed into it.
    MmuLoadBypass,
    /// Lets `tool` take its filament from `gate`.
    MmuMapTool {
        tool: usize,
        gate: usize,
    },
    /// Back to the configured tool-to-gate map.
    MmuResetToolMap,
    MmuEndlessSpool {
        enabled: bool,
    },
    /// Switches sync feedback of the active unit on or off.
    MmuSyncFeedback {
        enabled: bool,
    },
    /// Moves a gate into an EndlessSpool group; the other gates keep theirs.
    SetEndlessSpoolGroup {
        gate: usize,
        group: u32,
    },
    /// Puts a Spoolman spool into a gate; `None` takes the spool out of the record.
    AssignGateSpool {
        gate: usize,
        spool_id: Option<u32>,
    },
    /// Sets material or colour of a gate in Happy Hare's gate map (without Spoolman); `None` keeps the value.
    SetGateFilament {
        gate: usize,
        material: Option<String>,
        color: Option<[u8; 3]>,
    },
    // A lane of Happy Hare or AFC alike (`docs/multi-tool.md`, D2); resolved into the commands of its source.
    /// Loads the lane into the toolhead (unloading another one first where the source does that).
    LoadLane {
        lane: LaneId,
    },
    /// Unloads the lane from the toolhead.
    UnloadLane {
        lane: LaneId,
    },
    /// Ejects the filament of the lane out of its unit.
    EjectLane {
        lane: LaneId,
    },
    /// Puts a Spoolman spool into the lane; `None` takes it out.
    AssignLaneSpool {
        lane: LaneId,
        spool_id: Option<u32>,
    },
    /// Gives the lane the values of its spool in Spoolman again, where the source keeps a copy of them (Happy Hare
    /// renews all gates at once, AFC the lane).
    RefreshLaneSpool {
        lane: LaneId,
    },
    /// Sets material or colour of the lane where the source keeps them; `None` keeps the value.
    SetLaneFilament {
        lane: LaneId,
        material: Option<String>,
        color: Option<[u8; 3]>,
    },
    /// Sets the nozzle temperature in °C the source loads the lane at outside a print, where it keeps one.
    SetLaneTemperature {
        lane: LaneId,
        temperature: f64,
    },
    /// Maps the slicer tool `T<tool>` to the lane; AFC swaps it with the lane that had it.
    MapToolToLane {
        tool: usize,
        lane: LaneId,
    },
    /// Back to the configured tool map of the source in charge.
    ResetToolMap,
    /// Clears AFC's error state (`RESET_FAILURE`); moves nothing and does not resume.
    AfcResetFailure,
    /// Switches AFC's quiet mode on or off; its speed stays.
    AfcQuietMode {
        enabled: bool,
    },
    /// Switches AFC's virtual bypass (`SET_FILAMENT_SENSOR SENSOR=virtual_bypass`); AFC refuses it while a lane is loaded.
    AfcBypass {
        enabled: bool,
    },
    /// Pulls the filament of an AFC lane back out of the hub (`AFC_LANE_RESET`).
    AfcResetLane {
        lane: String,
    },
    // Spoolman
    /// The spool Moonraker tracks the filament use of; `None` for none.
    SetActiveSpool {
        spool_id: Option<u32>,
    },
    /// Puts a Spoolman spool into the variable `spool_id` of the tool macro `T<n>` (the convention of Fluidd and
    /// Mainsail); `None` takes it out. Resolved into G-code that also saves it where `[save_variables]` exists.
    AssignToolSpool {
        tool: usize,
        spool_id: Option<u32>,
    },
    /// Sets the weight of a spool from a measurement; `weight` is the gross weight of the spool in grams.
    MeasureSpool {
        spool_id: u32,
        weight: f64,
    },
    // Klipper and host
    EmergencyStop,
    RestartKlipper,
    FirmwareRestart,
    SetPowerDevice {
        device: String,
        on: bool,
    },
    SetWledStrip {
        strip: String,
        action: StripAction,
    },
    RestartService {
        service: String,
    },
    RebootHost,
    ShutdownHost,
    RefreshUpdates,
    Upgrade {
        name: String,
    },
    /// Every component with an update, one after the other (Moonraker's order: system, extras, Klipper, Moonraker).
    UpgradeAll,
}

impl Command {
    /// The call of the source that carries out this command; `None` if the command would have no effect.
    pub fn to_call(&self) -> Option<Call> {
        let call = match self {
            // Klipper
            Self::StartPrint { filename } => klipper::start_print(filename),
            Self::DeleteFile { path } => files::delete_file(path),
            Self::PausePrint => klipper::pause_print(),
            Self::ResumePrint => klipper::resume_print(),
            Self::CancelPrint => klipper::cancel_print(),
            Self::ClearPrint => run_gcode(klipper::SDCARD_RESET_FILE),
            Self::EmergencyStop => klipper::emergency_stop(),
            Self::RestartKlipper => klipper::restart(),
            Self::FirmwareRestart => klipper::firmware_restart(),
            Self::Home { x, y, z } => run_gcode(klipper::home(*x, *y, *z)),
            Self::Move { planned } => run_gcode(klipper::move_axes(planned)),
            Self::DisableMotors => run_gcode(klipper::DISABLE_MOTORS),
            Self::QuadGantryLevel => run_gcode(klipper::QUAD_GANTRY_LEVEL),
            Self::ZTiltAdjust => run_gcode(klipper::Z_TILT_ADJUST),
            Self::SetHeaterTarget { heater, target } => run_gcode(klipper::heater_target(heater, *target)),
            Self::PidCalibrate { heater, target } => run_gcode(klipper::pid_calibrate(heater, *target)),
            Self::SetFanSpeed { fan, speed } => run_gcode(klipper::fan_speed(fan, *speed)?),
            Self::SetLed { led, red, green, blue, white } => {
                run_gcode(klipper::set_led(led, [*red, *green, *blue, *white]))
            }
            Self::SetTuning { key, value } => run_gcode(key.gcode(*value)),
            Self::AdjustZOffset { delta } => run_gcode(klipper::adjust_z_offset(*delta)),
            Self::ResetZOffset => run_gcode(klipper::RESET_Z_OFFSET),
            Self::ApplyZOffsetToProbe => run_gcode(klipper::APPLY_Z_OFFSET_TO_PROBE),
            Self::ApplyZOffsetToEndstop => run_gcode(klipper::APPLY_Z_OFFSET_TO_ENDSTOP),
            Self::ApplyZOffsetToTap => run_gcode(klipper::APPLY_Z_OFFSET_TO_TAP),
            Self::SetSpeedFactor { percent } => run_gcode(klipper::speed_factor(*percent)),
            Self::SaveConfig => run_gcode(klipper::SAVE_CONFIG),
            Self::CalibrateBedMesh => run_gcode(klipper::BED_MESH_CALIBRATE),
            Self::LoadBedMesh { profile } => run_gcode(klipper::load_bed_mesh(profile)?),
            Self::ClearBedMesh => run_gcode(klipper::BED_MESH_CLEAR),
            Self::SaveBedMesh { profile } => run_gcode(klipper::save_bed_mesh(profile)?),
            Self::RemoveBedMesh { profile } => run_gcode(klipper::remove_bed_mesh(profile)?),
            Self::CalculateScrewsTilt => run_gcode(klipper::SCREWS_TILT_CALCULATE),
            Self::AdjustBedScrews => run_gcode(klipper::BED_SCREWS_ADJUST),
            Self::ProbeCalibrate => run_gcode(klipper::PROBE_CALIBRATE),
            Self::ZEndstopCalibrate => run_gcode(klipper::Z_ENDSTOP_CALIBRATE),
            Self::EddyCalibrate { chip } => run_gcode(klipper::eddy_calibrate(chip)?),
            Self::EddyDriveCurrent { chip } => run_gcode(klipper::eddy_drive_current(chip)?),
            Self::EddyTapCalibrate { step } => run_gcode(klipper::eddy_tap(*step)),
            Self::TestZ { step } => run_gcode(klipper::test_z(*step)),
            Self::AcceptCalibration => run_gcode(klipper::ACCEPT),
            Self::ScrewAdjusted => run_gcode(klipper::ADJUSTED),
            Self::AbortCalibration => run_gcode(klipper::ABORT),
            Self::Extrude { length, speed } => run_gcode(klipper::extrude(*length, *speed)),
            Self::ActivateExtruder { extruder } => run_gcode(klipper::activate_extruder(extruder)?),
            Self::RunMacro { name } => run_gcode(name.clone()),
            Self::RunGcode { script } | Self::SetupScript { script, .. } => run_gcode(script.clone()),
            Self::ExcludeObject { name } => run_gcode(klipper::exclude_object(name)?),
            Self::SetFilamentSensor { sensor, enabled } => {
                let (_, name) = sensor.split_once(' ')?;
                run_gcode(klipper::set_filament_sensor(name, *enabled)?)
            }
            // Klipper plugins
            Self::SetLedEffect { effect, on } => run_gcode(led_effect::set_effect(effect, *on)),
            Self::PickUpHead { head } => run_gcode(toolchanger::commands::pick_up(head)?),
            Self::RunTool { tool } => run_gcode(format!("T{tool}")),
            Self::InitializeToolchanger { recover } => run_gcode(toolchanger::commands::initialize(*recover)),
            Self::MmuSelectGate { gate } => run_gcode(mmu::select_gate(*gate)),
            Self::MmuLoad => run_gcode(mmu::LOAD),
            Self::MmuLoadGate { gate } => run_gcode(mmu::load_gate(*gate)),
            Self::MmuUnload => run_gcode(mmu::UNLOAD),
            Self::MmuEject { gate } => run_gcode(mmu::eject(*gate)),
            Self::MmuHome => run_gcode(mmu::HOME),
            Self::MmuRecover => run_gcode(mmu::RECOVER),
            Self::MmuUnlock => run_gcode(mmu::UNLOCK),
            Self::MmuMotorsOff => run_gcode(mmu::MOTORS_OFF),
            Self::MmuCheckGates { gates } => run_gcode(mmu::check_gates(*gates)),
            Self::MmuPreload { gate } => run_gcode(mmu::preload(*gate)),
            Self::MmuServo { position } => run_gcode(mmu::servo(*position)),
            Self::MmuSelectBypass => run_gcode(mmu::SELECT_BYPASS),
            Self::MmuLoadBypass => run_gcode(mmu::load_bypass()),
            Self::MmuMapTool { tool, gate } => run_gcode(mmu::map_tool(*tool, *gate)),
            Self::MmuResetToolMap => run_gcode(mmu::RESET_TOOL_MAP),
            Self::MmuEndlessSpool { enabled } => run_gcode(mmu::endless_spool(*enabled)),
            Self::MmuSyncFeedback { enabled } => run_gcode(mmu::sync_feedback(*enabled)),
            // Moonraker's components
            Self::SetActiveSpool { spool_id } => spoolman::set_active_spool(*spool_id),
            Self::MeasureSpool { spool_id, weight } => spoolman::measure_spool(*spool_id, *weight),
            Self::SetPowerDevice { device, on } => power::switch_device(device, *on),
            Self::SetWledStrip { strip, action } => wled::post_strip(strip, *action),
            Self::RestartService { service } => machine::restart_service(service),
            Self::RebootHost => machine::reboot(),
            Self::ShutdownHost => machine::shutdown(),
            Self::RefreshUpdates => update_manager::refresh(),
            Self::Upgrade { name } => update_manager::upgrade(name),
            Self::UpgradeAll => update_manager::upgrade_all(),
            // Intents are resolved before; none of them is a call of its own.
            Self::Jog { .. }
            | Self::MoveTo { .. }
            | Self::Drive { .. }
            | Self::Level
            | Self::CalibrateZ
            | Self::CalibrateEddyDriveCurrent
            | Self::MoveToBedCentre { .. }
            | Self::StepHeater { .. }
            | Self::ApplyPreset { .. }
            | Self::CoolDown
            | Self::SetLight { .. }
            | Self::ToggleLight { .. }
            | Self::StepTuning { .. }
            | Self::ResetTuning { .. }
            | Self::ApplyZOffset
            | Self::LoadFilament
            | Self::UnloadFilament
            | Self::PauseAtLayer { .. }
            | Self::ClearLayerPause
            | Self::SetGateFilament { .. }
            | Self::SetEndlessSpoolGroup { .. }
            | Self::DropHead
            | Self::ExtrudeDockedHead { .. }
            | Self::LoadLane { .. }
            | Self::UnloadLane { .. }
            | Self::EjectLane { .. }
            | Self::AssignGateSpool { .. }
            | Self::AssignLaneSpool { .. }
            | Self::RefreshLaneSpool { .. }
            | Self::SetLaneFilament { .. }
            | Self::SetLaneTemperature { .. }
            | Self::MapToolToLane { .. }
            | Self::ResetToolMap
            | Self::AfcResetFailure
            | Self::AfcQuietMode { .. }
            | Self::AfcBypass { .. }
            | Self::AfcResetLane { .. }
            | Self::AssignToolSpool { .. } => return None,
        };
        Some(call)
    }

    /// The command changes what Spoolman knows or which spool sits where, so the spools have to be read again when
    /// it succeeded. Asked of the command as sent, before it is resolved into G-code.
    pub fn changes_spools(&self) -> bool {
        matches!(
            self,
            Self::SetActiveSpool { .. }
                | Self::MeasureSpool { .. }
                | Self::AssignGateSpool { .. }
                | Self::AssignLaneSpool { .. }
                | Self::AssignToolSpool { .. }
                | Self::RefreshLaneSpool { .. }
        )
    }

    /// What this command would do to a running print. Without a wildcard on purpose: a new command does not compile
    /// until someone has decided this for it.
    fn print_effect(&self) -> PrintEffect {
        match self {
            Self::PidCalibrate { .. }
            | Self::SaveConfig
            | Self::RestartKlipper
            | Self::FirmwareRestart
            | Self::RestartService { .. }
            | Self::RebootHost
            | Self::ShutdownHost
            | Self::Upgrade { .. }
            | Self::UpgradeAll
            | Self::ClearPrint => PrintEffect::Interrupts,
            Self::Home { .. }
            | Self::DisableMotors
            | Self::Level
            | Self::QuadGantryLevel
            | Self::ZTiltAdjust
            | Self::CalibrateBedMesh
            | Self::CalculateScrewsTilt
            | Self::AdjustBedScrews
            | Self::CalibrateZ
            | Self::ProbeCalibrate
            | Self::ZEndstopCalibrate
            | Self::CalibrateEddyDriveCurrent
            | Self::EddyCalibrate { .. }
            | Self::EddyDriveCurrent { .. }
            | Self::MoveToBedCentre { .. }
            | Self::EddyTapCalibrate { .. } => PrintEffect::MovesAndLosesPosition,
            Self::LoadBedMesh { .. } | Self::ClearBedMesh => PrintEffect::LosesPosition,
            Self::Jog { .. }
            | Self::MoveTo { .. }
            | Self::Drive { .. }
            | Self::Move { .. }
            | Self::Extrude { .. }
            | Self::ExtrudeDockedHead { .. }
            | Self::ActivateExtruder { .. }
            | Self::LoadFilament
            | Self::UnloadFilament
            | Self::MmuSelectGate { .. }
            | Self::MmuLoad
            | Self::MmuLoadGate { .. }
            | Self::MmuUnload
            | Self::MmuEject { .. }
            | Self::MmuHome
            | Self::MmuMotorsOff
            | Self::MmuCheckGates { .. }
            | Self::MmuPreload { .. }
            | Self::MmuServo { .. }
            | Self::PickUpHead { .. }
            | Self::RunTool { .. }
            | Self::DropHead
            | Self::InitializeToolchanger { .. }
            | Self::MmuSelectBypass
            | Self::MmuLoadBypass
            | Self::LoadLane { .. }
            | Self::UnloadLane { .. }
            | Self::EjectLane { .. }
            | Self::AfcResetLane { .. } => PrintEffect::Moves,
            Self::StartPrint { .. }
            | Self::DeleteFile { .. }
            | Self::PausePrint
            | Self::ResumePrint
            | Self::CancelPrint
            | Self::PauseAtLayer { .. }
            | Self::ClearLayerPause
            | Self::SetHeaterTarget { .. }
            | Self::StepHeater { .. }
            | Self::ApplyPreset { .. }
            | Self::CoolDown
            | Self::SetFanSpeed { .. }
            | Self::SetLight { .. }
            | Self::ToggleLight { .. }
            | Self::SetLed { .. }
            | Self::SetLedEffect { .. }
            | Self::AdjustZOffset { .. }
            | Self::ResetZOffset
            | Self::ApplyZOffset
            | Self::ApplyZOffsetToProbe
            | Self::ApplyZOffsetToEndstop
            | Self::ApplyZOffsetToTap
            | Self::SetSpeedFactor { .. }
            | Self::SetTuning { .. }
            | Self::StepTuning { .. }
            | Self::ResetTuning { .. }
            | Self::SaveBedMesh { .. }
            | Self::RemoveBedMesh { .. }
            | Self::TestZ { .. }
            | Self::AcceptCalibration
            | Self::ScrewAdjusted
            | Self::AbortCalibration
            | Self::RunMacro { .. }
            | Self::RunGcode { .. }
            | Self::ExcludeObject { .. }
            | Self::SetFilamentSensor { .. }
            | Self::MmuRecover
            | Self::MmuUnlock
            | Self::MmuMapTool { .. }
            | Self::MmuResetToolMap
            | Self::MmuEndlessSpool { .. }
            | Self::MmuSyncFeedback { .. }
            | Self::SetEndlessSpoolGroup { .. }
            | Self::AssignGateSpool { .. }
            | Self::SetGateFilament { .. }
            | Self::AssignLaneSpool { .. }
            | Self::RefreshLaneSpool { .. }
            | Self::SetLaneFilament { .. }
            | Self::SetLaneTemperature { .. }
            | Self::MapToolToLane { .. }
            | Self::ResetToolMap
            | Self::AfcResetFailure
            | Self::AfcQuietMode { .. }
            | Self::AfcBypass { .. }
            | Self::SetActiveSpool { .. }
            | Self::AssignToolSpool { .. }
            | Self::MeasureSpool { .. }
            | Self::EmergencyStop
            | Self::SetPowerDevice { .. }
            | Self::SetWledStrip { .. }
            | Self::RefreshUpdates => PrintEffect::Nothing,
            Self::SetupScript { effect, .. } => match effect {
                SetupEffect::Moves => PrintEffect::MovesAndLosesPosition,
                SetupEffect::Extrudes => PrintEffect::Moves,
                SetupEffect::Heats => PrintEffect::Interrupts,
                SetupEffect::Quiet => PrintEffect::Nothing,
            },
        }
    }

    /// Why this command is refused while a print runs, if it is: the same three checks, in the same order, whether the
    /// command is carried out or a button for it is only drawn.
    pub fn refusal_during_print(&self, status: &PrinterStatus) -> Option<CommandError> {
        if self.moves_machine() && status.print_moving() {
            Some(CommandError::PrintMovesMachine)
        } else if self.loses_print_position() && status.print_running() {
            Some(CommandError::PrintNeedsPosition)
        } else if self.interrupts_print() && status.print_running() {
            Some(CommandError::PrintRunning)
        } else {
            None
        }
    }

    /// Restarts, reboots and updates end a running print (`SAVE_CONFIG` restarts Klipper: klippy/configfile.py
    /// `cmd_SAVE_CONFIG`, `request_exit('restart')`), `SDCARD_RESET_FILE` stops it and `PID_CALIBRATE` switches the
    /// heater off and blocks Klipper; they are refused while one runs
    /// ([`PrinterStatus::print_running`](crate::sources::PrinterStatus::print_running)).
    pub fn interrupts_print(&self) -> bool {
        self.print_effect() == PrintEffect::Interrupts
    }

    /// Changes the position or the leveling a paused print resumes from (homing, leveling, probing, another bed mesh,
    /// motors off); refused for the whole print, pause included. What a pause is for (moving away, extruding, the MMU, the heads) stays
    /// allowed.
    pub fn loses_print_position(&self) -> bool {
        matches!(self.print_effect(), PrintEffect::LosesPosition | PrintEffect::MovesAndLosesPosition)
    }

    /// Moves the axes, the extruder or the MMU on its own; refused while the print moves the machine
    /// ([`PrinterStatus::print_moving`](crate::sources::PrinterStatus::print_moving)), allowed while it is paused.
    /// The Move and Filament pages are locked then, too; G-code typed in the console is up to the person.
    pub fn moves_machine(&self) -> bool {
        matches!(self.print_effect(), PrintEffect::Moves | PrintEffect::MovesAndLosesPosition)
    }
}
