//! What the open step offers beyond its fixed controls: buttons that send a script, numbers the person enters, values
//! the core works out from them, and short notes on what the step shows. The app only words and draws them.

use super::catalog::{Availability, Helper, HelperId, Step, StepId};
use super::changer::changer_detail;
use super::endstop_phase::phase_detail;
use super::extruder::extruder_detail;
use super::hardware::hardware_detail;
use super::load_cell::load_cell_detail;
use super::probe::probe_detail;
use super::resonance::resonance_detail;
use super::results::{ResultKey, SetupResults};
use crate::commands::{Command, SetupEffect};
use crate::domain::macro_runs::macro_name;
use crate::sources::PrinterStatus;
use crate::sources::klipper::commands as klipper;
use crate::sources::klipper::{CentreOf, EddyTap, ScrewAdjustment, Setup, TwistAxis, tap_height_fits};
use std::collections::BTreeMap;

/// A button of a step beside its fixed ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ActionId {
    /// `AXIS_TWIST_COMPENSATION_CALIBRATE AXIS=X` or `Y`.
    TwistX,
    TwistY,
    /// `BED_MESH_CALIBRATE ADAPTIVE=1`.
    MeasureAdaptive,
    /// The Eddy probe's steps.
    DriveCurrent,
    CentreNozzle,
    CentreSensor,
    HomeXy,
    /// `SET_STEPPER_ENABLE STEPPER=stepper_z` and `SET_KINEMATIC_POSITION Z=25` of the first setup.
    SetZ,
    PaperTest,
    /// `PROBE_EDDY_CURRENT_CALIBRATE … MANUAL_METHOD=tap`.
    TapZHeights,
    TapGuess,
    TapRefine,
    TapVerify,
    DriftStart,
    DriftNext,
    DriftComplete,
    DriftAbort,
    /// The extruder's steps: heat to the entered temperature or switch off.
    Heat,
    HeatOff,
    /// Asks the rotation distance in use, then extrudes the entered length slowly.
    Extrude,
    /// `SET_EXTRUDER_ROTATION_DISTANCE … DISTANCE=` with the worked-out value, or again with the last set one.
    SetRotation,
    SetRotationAgain,
    /// The resonance steps; the hardware check queries each accelerometer on its own (subject: its section).
    QueryAccelerometer,
    AxesNoise,
    ShaperX,
    ShaperY,
    /// The hardware check: `QUERY_ENDSTOPS`, `STEPPER_BUZZ` (subject: the stepper), `QUERY_PROBE` and the BLTouch's pin.
    QueryEndstops,
    Buzz,
    QueryProbe,
    PinDown,
    PinUp,
    TouchMode,
    /// The probe's steps: `PROBE_ACCURACY`; the X/Y offset by probing (`PROBE`, `GET_POSITION`), lifting Z and
    /// reading where the nozzle stands (`GET_POSITION`).
    ProbeAccuracy,
    ProbePoint,
    LiftZ,
    NozzleHere,
    /// The load cell's steps: diagnose, the calibration and the commands it waits for, the test tap.
    LoadCellDiagnose,
    LoadCellCalibrate,
    LoadCellTare,
    LoadCellGrams,
    LoadCellAccept,
    LoadCellAbort,
    TestTap,
    /// `BED_TILT_CALIBRATE`, `DELTA_CALIBRATE`.
    BedTilt,
    DeltaCalibrate,
    /// `ENDSTOP_PHASE_CALIBRATE` without a stepper (the report) and with one (subject: the stepper).
    PhaseReport,
    PhaseCalibrate,
    /// Happy Hare: select the gate the commands act on, move filament, set the gear from what was measured, then the
    /// encoder, one or all other gates and the bowden (automatic, or from filament put in by hand).
    SelectGate,
    MoveFilament,
    SetGear,
    MeasureEncoder,
    MeasureGate,
    MeasureGates,
    MeasureBowden,
    BowdenByHand,
    /// AFC: one lane, all lanes of its unit, the way to the TD-1, and pulling a lane back after a failure.
    MeasureLane,
    MeasureLanes,
    MeasureTd1,
    BackToHub,
}

impl ActionId {
    const ALL: [Self; 59] = all_variants![
        ActionId:
            TwistX, TwistY, MeasureAdaptive, DriveCurrent, CentreNozzle, CentreSensor, HomeXy, SetZ,
            PaperTest, TapZHeights, TapGuess, TapRefine, TapVerify, DriftStart, DriftNext, DriftComplete,
            DriftAbort, Heat, HeatOff, Extrude, SetRotation, SetRotationAgain, QueryAccelerometer,
            AxesNoise, ShaperX, ShaperY, QueryEndstops, Buzz, QueryProbe, PinDown, PinUp, TouchMode,
            ProbeAccuracy, ProbePoint, LiftZ, NozzleHere, LoadCellDiagnose, LoadCellCalibrate,
            LoadCellTare, LoadCellGrams, LoadCellAccept, LoadCellAbort, TestTap, BedTilt, DeltaCalibrate,
            PhaseReport, PhaseCalibrate, SelectGate, MoveFilament, SetGear, MeasureEncoder, MeasureGate,
            MeasureGates, MeasureBowden, BowdenByHand, MeasureLane, MeasureLanes, MeasureTd1, BackToHub,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::TwistX => "twist_x",
            Self::TwistY => "twist_y",
            Self::MeasureAdaptive => "measure_adaptive",
            Self::DriveCurrent => "drive_current",
            Self::CentreNozzle => "centre_nozzle",
            Self::CentreSensor => "centre_sensor",
            Self::HomeXy => "home_xy",
            Self::SetZ => "set_z",
            Self::PaperTest => "paper_test",
            Self::TapZHeights => "tap_z_heights",
            Self::TapGuess => "tap_guess",
            Self::TapRefine => "tap_refine",
            Self::TapVerify => "tap_verify",
            Self::DriftStart => "drift_start",
            Self::DriftNext => "drift_next",
            Self::DriftComplete => "drift_complete",
            Self::DriftAbort => "drift_abort",
            Self::Heat => "heat",
            Self::HeatOff => "heat_off",
            Self::Extrude => "extrude",
            Self::SetRotation => "set_rotation",
            Self::SetRotationAgain => "set_rotation_again",
            Self::QueryAccelerometer => "query_accelerometer",
            Self::AxesNoise => "axes_noise",
            Self::ShaperX => "shaper_x",
            Self::ShaperY => "shaper_y",
            Self::QueryEndstops => "query_endstops",
            Self::Buzz => "buzz",
            Self::QueryProbe => "query_probe",
            Self::PinDown => "pin_down",
            Self::PinUp => "pin_up",
            Self::TouchMode => "touch_mode",
            Self::ProbeAccuracy => "probe_accuracy",
            Self::ProbePoint => "probe_point",
            Self::LiftZ => "lift_z",
            Self::NozzleHere => "nozzle_here",
            Self::LoadCellDiagnose => "load_cell_diagnose",
            Self::LoadCellCalibrate => "load_cell_calibrate",
            Self::LoadCellTare => "load_cell_tare",
            Self::LoadCellGrams => "load_cell_grams",
            Self::LoadCellAccept => "load_cell_accept",
            Self::LoadCellAbort => "load_cell_abort",
            Self::TestTap => "test_tap",
            Self::BedTilt => "bed_tilt",
            Self::DeltaCalibrate => "delta_calibrate",
            Self::PhaseReport => "phase_report",
            Self::PhaseCalibrate => "phase_calibrate",
            Self::SelectGate => "select_gate",
            Self::MoveFilament => "move_filament",
            Self::SetGear => "set_gear",
            Self::MeasureEncoder => "measure_encoder",
            Self::MeasureGate => "measure_gate",
            Self::MeasureGates => "measure_gates",
            Self::MeasureBowden => "measure_bowden",
            Self::BowdenByHand => "bowden_by_hand",
            Self::MeasureLane => "measure_lane",
            Self::MeasureLanes => "measure_lanes",
            Self::MeasureTd1 => "measure_td1",
            Self::BackToHub => "back_to_hub",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.key() == key)
    }
}

/// A button: what it sends, whether a print allows it now, and whether the app asks first.
#[derive(Clone, Debug, PartialEq)]
pub struct StepAction {
    pub id: ActionId,
    /// What one of several buttons of the same kind is for: a stepper, an accelerometer; `None` for a single one.
    pub subject: Option<String>,
    pub command: Command,
    pub availability: Availability,
    pub confirm: bool,
}

/// Between an action's key and its subject in [`action_key`].
const SUBJECT_SEPARATOR: char = ':';

/// The key the app sends back for `action`: `<action key>` or `<action key>:<subject>` (`buzz:stepper_x`).
pub fn action_key(action: &StepAction) -> String {
    match &action.subject {
        Some(subject) => format!("{}{SUBJECT_SEPARATOR}{subject}", action.id.key()),
        None => action.id.key().to_owned(),
    }
}

/// A number the person enters at a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum InputId {
    /// The probe temperature a drift calibration ends at (°C).
    DriftTarget,
    /// The nozzle temperature to extrude at (°C).
    ExtrudeTemperature,
    /// How far to extrude for the measurement (mm).
    ExtrudeLength,
    /// What is left from the extruder to the mark after extruding (mm).
    RestToMark,
    /// The known weight on the load cell for `CALIBRATE GRAMS=` (g).
    LoadGrams,
    /// How far the gear moves the filament for the measurement (mm).
    FilamentLength,
    /// How far the filament really came (mm).
    MeasuredLength,
    /// Slightly less than the bowden length (mm), for a measurement by collision.
    BowdenEstimate,
}

impl InputId {
    const ALL: [Self; 8] = all_variants![
        InputId:
            DriftTarget, ExtrudeTemperature, ExtrudeLength, RestToMark, LoadGrams, FilamentLength,
            MeasuredLength, BowdenEstimate,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::LoadGrams => "load_grams",
            Self::DriftTarget => "drift_target",
            Self::ExtrudeTemperature => "extrude_temperature",
            Self::ExtrudeLength => "extrude_length",
            Self::RestToMark => "rest_to_mark",
            Self::FilamentLength => "filament_length",
            Self::MeasuredLength => "measured_length",
            Self::BowdenEstimate => "bowden_estimate",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|input| input.key() == key)
    }
}

/// Which entered number: per helper, step, target and input.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct InputKey {
    pub helper: HelperId,
    pub step: StepId,
    pub target: Option<String>,
    pub input: InputId,
}

/// The numbers entered while the app runs; not stored.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepInputs(pub BTreeMap<InputKey, f64>);

impl StepInputs {
    /// A step has a new result: numbers read off the measurement before it are dropped. The rest to the mark belongs to
    /// one extrusion; with the next one it would give a wrong rotation distance.
    pub fn result_arrived(&mut self, key: &ResultKey) {
        let read_off = match (key.helper, key.step) {
            (HelperId::Extruder, StepId::Extrude) => InputId::RestToMark,
            (HelperId::FilamentChanger, StepId::FilamentMove) => InputId::MeasuredLength,
            _ => return,
        };
        self.0.retain(|entered, _| entered.input != read_off || entered.target != key.target);
    }
}

/// An entry field of the open step: its value (`None` until entered) and the range the core accepts (`None`: Klipper
/// sets no bound).
#[derive(Clone, Debug, PartialEq)]
pub struct StepInput {
    pub id: InputId,
    pub value: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl StepInput {
    /// Whether the entered value lies in the range.
    pub fn is_valid(&self) -> bool {
        self.value
            .is_some_and(|value| self.min.is_none_or(|min| value >= min) && self.max.is_none_or(|max| value <= max))
    }
}

/// A short note on the open step; the app words it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepNote {
    /// Profiles are saved and none is active: Klipper loads none after a restart (`docs/Bed_Mesh.md` l.529-550).
    ProfileNotLoaded,
    /// The probe's X/Y offsets must be right before, and dockable probes do not suit
    /// (`docs/Axis_Twist_Compensation.md` l.19-20, l.24-54). The question before the start says that it clears the
    /// axis's compensation at once, which an abort leaves off until a restart (`axis_twist_compensation.py` l.174, l.201).
    TwistPrerequisites,
    /// Drive current: the nozzle about 20 mm above the middle of the bed (`docs/Eddy_Probe.md` l.380-384).
    DriveCurrentHeight,
    /// First setup: by hand to about 20 mm, then Klipper takes Z as 25 mm without knowing it; moves down can reach the
    /// bed (`docs/Eddy_Probe.md` l.393-403).
    FirstSetupZUnknown,
    /// First setup needs `[force_move] enable_force_move: True` (`docs/Eddy_Probe.md` l.375-377).
    FirstSetupNeedsForceMove,
    /// Tap: nozzle clean, over the middle of the bed, the emergency stop at hand; the height is `TapHeightOff`'s
    /// (`docs/Eddy_Probe.md` l.270-340).
    TapRisk,
    /// Guess, refine, verify in this order; only verify keeps `tap_threshold` (`probe_eddy_current.py` l.422-437).
    TapOrder,
    /// The toolhead is outside the heights the tap steps need (`TAP_HEIGHT_MM`): a hint only.
    TapHeightOff,
    /// Drift: each sample is a paper test; the next one starts at the next temperature step or with Next; Complete
    /// keeps the result from 3 samples (`temperature_probe.py` l.152-166, l.428-431).
    DriftSamples,
    /// Every screw is under 6 minutes: the bed is level.
    ScrewsLevel,
    /// A screw needs more: turn it and measure again.
    ScrewsMeasureAgain,
    /// Moves of the extruder alone drive the active extruder only (`toolhead.extruder`).
    ExtruderNotActive,
    /// The flow factor (`M221`) scales the extruded length (`gcode_move.py` l.143, l.202).
    FlowFactorNotNormal,
    /// Mark the filament at the shown distance above the extruder's inlet, then extrude
    /// (`docs/Rotation_Distance.md` l.55-63).
    MarkFilament,
    /// There is no measured extrusion yet.
    ExtrudeFirst,
    /// It takes effect at once; `SAVE_CONFIG` does not keep it and a restart takes the configured value again: copy the
    /// line into the configuration (`extruder.py` l.111-131, `docs/G-Codes.md` l.485).
    RotationNotSaved,
    /// More than 2 mm off: set it, then measure again (`docs/Rotation_Distance.md` l.76-80).
    RotationMeasureAgain,
    /// The test shakes the machine hard: watch it, the emergency stop at hand, and do not repeat it often
    /// (`docs/Measuring_Resonances.md` l.450-453, l.896-904).
    ShaperRisk,
    /// X and Y are not homed; the test moves to its probe point (`resonance_tester.py` l.321-324).
    HomeFirst,
    /// `max_accel` goes into `[printer]` by hand, not above the suggestion (`docs/Measuring_Resonances.md` l.657-669,
    /// l.866-870).
    MaxAccelByHand,
    /// Move every axis off its endstop by hand: all read open; then press one endstop at a time and query again, it
    /// reads TRIGGERED (`docs/Config_checks.md` l.59-66).
    EndstopsByHand,
    /// Z homes on a load cell probe, which `QUERY_ENDSTOPS` cannot read: it always reports it open
    /// (`docs/Load_Cell.md` l.266-267, `probe.py` l.231-234).
    EndstopsNotLoadCellProbe,
    /// Move the axis to the middle by hand first; the motor moves 1 mm forward and back ten times
    /// (`docs/Config_checks.md` l.81-89).
    BuzzMidway,
    /// Buzz an extruder only without filament in it (`docs/Config_checks.md` l.101-106).
    BuzzNoFilament,
    /// Pin down, pin up; then pin down, touch mode, query (open), push the pin up gently with a fingernail, query
    /// (TRIGGERED), pin up (`docs/BLTouch.md` l.53-72).
    BlTouchOrder,
    /// Centre, put a mark under the probe, probe, lift Z, move the nozzle over the mark (Motion page), then read where
    /// the nozzle stands (`docs/Probe_Calibrate.md` l.9-38).
    ProbeOffsetSteps,
    /// `x_offset` and `y_offset` go into the probe's section by hand, then `RESTART` (`docs/Probe_Calibrate.md`
    /// l.40-44).
    ProbeOffsetByHand,
    /// Remove all load and tare, put a known weight on and enter it, then accept (`load_cell.py` l.158-163).
    LoadCellCalibrateSteps,
    /// Tap and probe with the nozzle at about 140 °C, below oozing, and clean (`docs/Load_Cell.md` l.269-306).
    LoadCellNozzle,
    /// A changed tilt needs the probe's Z offset, and a bed mesh where there is one, measured again
    /// (`docs/Probe_Calibrate.md` l.79-88).
    TiltRedoZOffset,
    /// The delta values take effect only after `SAVE_CONFIG` (`delta_calibrate.py` l.164-228,
    /// `docs/Delta_Calibrate.md` l.75-79).
    DeltaAfterSave,
    /// Home at least five times from different places before reading the phases (`docs/Endstop_Phase.md` l.47-51).
    PhaseHomeOften,
    /// Klipper has no phases yet: home at least once (`endstop_phase.py` l.210-213).
    PhaseNoStats,
    /// Read the phases first; they name the steppers that can be kept, a stepper without stats is refused
    /// (`endstop_phase.py` l.171-179, l.208-217).
    PhaseReportFirst,
    /// Z homes with `probe:z_virtual_endstop`, where the phase is not valid (`docs/Endstop_Phase.md` l.76-85).
    PhaseNotWithProbeEndstop,
    /// `SAVE_CONFIG` replaces the whole `[endstop_phase <stepper>]` section, its other options are lost; it takes effect
    /// after the restart (`endstop_phase.py` l.183-187).
    PhaseSaveDropsOptions,
    /// Happy Hare's command acts on the selected gate, and that is another one.
    GateNotSelected,
    /// Cut the filament flush where it leaves the gate, then move it and measure what came out.
    CutFilamentFlush,
    /// Filament is loaded: Happy Hare moves it all the same, on into the extruder.
    MovePushesOn,
    /// There is no moved length to measure, or it was used already.
    MoveFilamentFirst,
    /// The value counts for every gate of the unit.
    CountsForUnit,
    /// The unit of the chosen gate has nothing to calibrate here.
    NotForThisUnit,
    NotForThisLane,
    /// Happy Hare is switched off and refuses everything.
    ChangerDisabled,
    /// Filament is loaded, which the changer refuses.
    ChangerLoaded,
    /// AFC measures only a lane with filament at both switches.
    LaneNotLoaded,
    HubNotClear,
    /// The encoder must see the filament (`mmu_calibration_commands.py` L113).
    EncoderNeedsFilament,
    /// The first gate is the reference and set with the gear step (`mmu_calibration_mixins.py` L316-321).
    ReferenceGate,
    /// The entered length stays slightly below the real one (`mmu_calibration_commands.py` L413).
    BowdenEstimateBelow,
    /// By hand: push the filament up to the extruder gear first; Happy Hare measures the way back.
    BowdenByHandFirst,
    /// One lane is enough for each hub (`AFC_unit.py` L402-404).
    OneLanePerHub,
    /// 50 mm at a time with 5 s in between (`AFC_BoxTurtle.py` L403-406).
    Td1TakesLong,
}

/// What the open step offers beyond its fixed controls.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepDetail {
    pub actions: Vec<StepAction>,
    pub inputs: Vec<StepInput>,
    /// Values the core worked out from the inputs, by name.
    pub computed: Vec<(String, String)>,
    pub notes: Vec<StepNote>,
}

impl StepDetail {
    /// The macros the step's scripts call: their newest run is the step's console answer.
    pub fn script_macros(&self) -> Vec<String> {
        let script = |action: &StepAction| match &action.command {
            Command::SetupScript { script, .. } => Some(macro_name(script).to_owned()),
            _ => None,
        };
        self.actions.iter().filter_map(script).collect()
    }
}

/// The extras of `step` of `helper` for `target` (empty if the helper has none).
pub fn step_detail(
    setup: &Setup,
    status: &PrinterStatus,
    helper: &Helper,
    step: &Step,
    target: &str,
    inputs: &StepInputs,
    results: &SetupResults,
) -> StepDetail {
    let mut detail = StepDetail::default();
    match helper.id {
        HelperId::EddyProbe => eddy_detail(setup, status, step.id, inputs, &mut detail),
        HelperId::Extruder => extruder_detail(setup, status, step.id, target, inputs, results, &mut detail),
        HelperId::Resonances => resonance_detail(setup, status, step.id, results, &mut detail),
        HelperId::HardwareCheck => hardware_detail(setup, status, step.id, &mut detail),
        HelperId::Probe => probe_detail(setup, status, step.id, results, &mut detail),
        HelperId::LoadCell => load_cell_detail(status, step.id, target, inputs, &mut detail),
        HelperId::FilamentChanger => changer_detail(status, step.id, target, inputs, results, &mut detail),
        HelperId::EndstopPhase => phase_detail(setup, status, step.id, results, &mut detail),
        _ => other_detail(setup, status, helper.id, step.id, &mut detail),
    }
    detail
}

fn other_detail(setup: &Setup, status: &PrinterStatus, helper: HelperId, step: StepId, detail: &mut StepDetail) {
    match (helper, step) {
        (HelperId::BedMesh, StepId::AxisTwist) => {
            for axis in &setup.calibration.axis_twist {
                let id = match axis {
                    TwistAxis::X => ActionId::TwistX,
                    TwistAxis::Y => ActionId::TwistY,
                };
                let script = format!("{} AXIS={}", klipper::AXIS_TWIST_CALIBRATE, axis.letter());
                detail.actions.push(action(id, script, SetupEffect::Moves, true, status));
            }
            detail.notes.push(StepNote::TwistPrerequisites);
        }
        (HelperId::BedMesh, StepId::MeasureMesh) => {
            if setup.calibration.exclude_object {
                let script = format!("{} ADAPTIVE=1", klipper::BED_MESH_CALIBRATE);
                // The dialog says that a mesh over the objects of a file is not saved (`bed_mesh.py` l.548, l.786).
                detail.actions.push(action(ActionId::MeasureAdaptive, script, SetupEffect::Moves, false, status));
            }
            detail.notes.extend(profile_note(status));
        }
        (HelperId::BedMesh, StepId::MeshProfiles) => detail.notes.extend(profile_note(status)),
        (HelperId::Leveling, StepId::MeasureScrews) => detail.notes.extend(screws_note(&status.calibration.screws)),
        // Without a probe Klipper probes each point by paper test in `manual_probe` (`probe.py` l.480-495), which the
        // paper test controls show wherever it started.
        (HelperId::Leveling, StepId::BedTilt) => {
            let script = klipper::BED_TILT_CALIBRATE.to_owned();
            detail.actions.push(action(ActionId::BedTilt, script, SetupEffect::Moves, false, status));
            detail.notes.push(StepNote::TiltRedoZOffset);
        }
        (HelperId::Leveling, StepId::DeltaCalibrate) => {
            let script = klipper::DELTA_CALIBRATE.to_owned();
            detail.actions.push(action(ActionId::DeltaCalibrate, script, SetupEffect::Moves, false, status));
            detail.notes.extend([StepNote::DeltaAfterSave, StepNote::TiltRedoZOffset]);
        }
        _ => {}
    }
}

/// The Eddy probe's steps in the order of Klipper's guide.
fn eddy_detail(setup: &Setup, status: &PrinterStatus, step: StepId, inputs: &StepInputs, detail: &mut StepDetail) {
    let Some(chip) = setup.eddy_probe.as_deref() else { return };
    let send = |id, command, confirm| command_action(id, command, confirm, status);
    let centre = |id, over| send(id, Command::MoveToBedCentre { over }, false);
    let tap = |id, step| send(id, Command::EddyTapCalibrate { step }, false);
    match step {
        StepId::DriveCurrent => {
            detail.actions.push(centre(ActionId::CentreNozzle, CentreOf::Nozzle));
            detail.actions.push(send(ActionId::DriveCurrent, Command::CalibrateEddyDriveCurrent, false));
            detail.notes.push(StepNote::DriveCurrentHeight);
        }
        StepId::FirstSetup => {
            detail.actions.push(send(ActionId::HomeXy, Command::Home { x: true, y: true, z: false }, false));
            detail.actions.push(centre(ActionId::CentreNozzle, CentreOf::Nozzle));
            if setup.force_move {
                detail.actions.push(action(ActionId::SetZ, first_setup_script(), SetupEffect::Moves, true, status));
                detail.notes.push(StepNote::FirstSetupZUnknown);
            } else {
                detail.notes.push(StepNote::FirstSetupNeedsForceMove);
            }
        }
        StepId::ZHeights => {
            detail.actions.push(centre(ActionId::CentreNozzle, CentreOf::Nozzle));
            detail.actions.push(centre(ActionId::CentreSensor, CentreOf::Sensor));
            detail.actions.push(send(ActionId::PaperTest, Command::CalibrateZ, false));
            // Tap needs a calibrated threshold; Klipper offers the method only for an Eddy probe (l.1058-1060).
            if status.calibration.eddy.as_ref().is_some_and(|eddy| eddy.tap_threshold.current.is_some()) {
                let script = format!("{} CHIP={chip} MANUAL_METHOD=tap", klipper::EDDY_CALIBRATE);
                detail.actions.push(action(ActionId::TapZHeights, script, SetupEffect::Moves, true, status));
                detail.notes.push(StepNote::TapRisk);
            }
        }
        StepId::TapThreshold => {
            detail.actions.push(centre(ActionId::CentreNozzle, CentreOf::Nozzle));
            detail.actions.push(tap(ActionId::TapGuess, EddyTap::Guess));
            detail.actions.push(tap(ActionId::TapRefine, EddyTap::Refine));
            detail.actions.push(tap(ActionId::TapVerify, EddyTap::Verify));
            detail.notes.extend([StepNote::TapRisk, StepNote::TapOrder]);
            if !tap_height_fits(status.motion.live_position[2]) {
                detail.notes.push(StepNote::TapHeightOff);
            }
        }
        StepId::Drift => drift_detail(setup, status, chip, inputs, detail),
        _ => {}
    }
}

/// The first setup without homing: Z is switched on where the person put it and taken as 25 mm
/// (`docs/Eddy_Probe.md` l.393-399).
fn first_setup_script() -> String {
    format!("SET_STEPPER_ENABLE STEPPER=stepper_z\nSET_KINEMATIC_POSITION Z={FIRST_SETUP_Z_MM}")
}

/// The Z position the first setup gives the nozzle that stands about 20 mm above the bed (`docs/Eddy_Probe.md` l.397).
const FIRST_SETUP_Z_MM: u32 = 25;
/// `TEMPERATURE_PROBE_CALIBRATE` refuses fewer than 3 samples: `int((TARGET - now) / STEP + .5)` with STEP 2 °C
/// (`temperature_probe.py` l.357-367), so the target lies at least this far above the probe's temperature.
const DRIFT_MIN_RISE_C: f64 = 5.0;

fn drift_detail(setup: &Setup, status: &PrinterStatus, chip: &str, inputs: &StepInputs, detail: &mut StepDetail) {
    detail.notes.push(StepNote::DriftSamples);
    if status.calibration.drift_running {
        // Between the paper tests the calibration waits; the commands exist only now (l.369-377).
        let next = klipper::DRIFT_NEXT.to_owned();
        detail.actions.push(action(ActionId::DriftNext, next, SetupEffect::Moves, false, status));
        let complete = klipper::DRIFT_COMPLETE.to_owned();
        detail.actions.push(action(ActionId::DriftComplete, complete, SetupEffect::Moves, false, status));
        detail.actions.push(action(ActionId::DriftAbort, klipper::ABORT.to_owned(), SetupEffect::Moves, false, status));
        return;
    }
    let key = InputKey { helper: HelperId::EddyProbe, step: StepId::Drift, target: None, input: InputId::DriftTarget };
    let input = StepInput {
        id: InputId::DriftTarget,
        value: inputs.0.get(&key).copied(),
        min: status.calibration.drift_temperature.map(|now| (now + DRIFT_MIN_RISE_C).ceil()),
        max: setup.drift_max_temp,
    };
    let script = format!("{} PROBE={chip} TARGET={}", klipper::DRIFT_CALIBRATE, input.value.unwrap_or_default());
    let mut start = action(ActionId::DriftStart, script, SetupEffect::Moves, false, status);
    if !input.is_valid() && start.availability == Availability::Ready {
        start.availability = Availability::NeedsInput;
    }
    detail.actions.push(start);
    detail.inputs.push(input);
}

pub(super) fn action(
    id: ActionId,
    script: String,
    effect: SetupEffect,
    confirm: bool,
    status: &PrinterStatus,
) -> StepAction {
    command_action(id, Command::SetupScript { script, effect }, confirm, status)
}

/// One of several buttons of the same kind, for `subject` (a stepper, an accelerometer).
pub(super) fn subject_action(
    id: ActionId,
    subject: &str,
    script: String,
    effect: SetupEffect,
    status: &PrinterStatus,
) -> StepAction {
    StepAction { subject: Some(subject.to_owned()), ..action(id, script, effect, false, status) }
}

/// A button that sends `command`, locked as a print refuses it.
pub(super) fn command_action(id: ActionId, command: Command, confirm: bool, status: &PrinterStatus) -> StepAction {
    let availability = command.refusal_during_print(status).map_or(Availability::Ready, Availability::Locked);
    StepAction { id, subject: None, command, availability, confirm }
}

/// Whether profiles are saved but none is active.
pub fn mesh_profile_not_loaded(status: &PrinterStatus) -> bool {
    status.calibration.bed_mesh.as_ref().is_some_and(|mesh| mesh.active.is_empty() && !mesh.profiles.is_empty())
}

fn profile_note(status: &PrinterStatus) -> Option<StepNote> {
    mesh_profile_not_loaded(status).then_some(StepNote::ProfileNotLoaded)
}

/// Whether the last measurement found every screw level; `None` without one.
pub fn screws_level(screws: &[ScrewAdjustment]) -> Option<bool> {
    let turned: Vec<&ScrewAdjustment> = screws.iter().filter(|screw| !screw.is_base).collect();
    (!turned.is_empty()).then(|| turned.iter().all(|screw| screw.is_level()))
}

fn screws_note(screws: &[ScrewAdjustment]) -> Option<StepNote> {
    screws_level(screws).map(|level| if level { StepNote::ScrewsLevel } else { StepNote::ScrewsMeasureAgain })
}

/// The action of the open step with `key` as [`action_key`] forms it, if the step has it.
pub fn find_action<'a>(detail: &'a StepDetail, key: &str) -> Option<&'a StepAction> {
    let (id, subject) = match key.split_once(SUBJECT_SEPARATOR) {
        Some((id, subject)) => (id, Some(subject)),
        None => (key, None),
    };
    let id = ActionId::from_key(id)?;
    detail.actions.iter().find(|action| action.id == id && action.subject.as_deref() == subject)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::CommandError;
    use crate::domain::setup::catalog;
    use crate::sources::klipper::{BedMeshState, CalibrationSetup, EddyProbe, KlippyState, PrintState};

    fn mesh_setup(calibration: CalibrationSetup) -> Setup {
        Setup { calibration: CalibrationSetup { bed_mesh: true, ..calibration }, ..Setup::default() }
    }

    fn detail_of(setup: &Setup, status: &PrinterStatus, step: StepId) -> StepDetail {
        let helpers = catalog(setup, status);
        let helper = helpers.iter().find(|helper| helper.steps.iter().any(|candidate| candidate.id == step)).unwrap();
        let step = helper.steps.iter().find(|candidate| candidate.id == step).unwrap();
        step_detail(setup, status, helper, step, "", &StepInputs::default(), &SetupResults::default())
    }

    fn screw(is_base: bool, turns: &str) -> ScrewAdjustment {
        ScrewAdjustment { name: "screw".into(), z: 0.0, is_base, clockwise: true, turns: turns.into() }
    }

    #[test]
    fn axis_twist_comes_before_the_mesh_with_a_button_per_configured_axis() {
        let setup = mesh_setup(CalibrationSetup { axis_twist: vec![TwistAxis::X], ..CalibrationSetup::default() });
        let status = PrinterStatus::default();
        let ids: Vec<StepId> = catalog(&setup, &status)[0].steps.iter().map(|step| step.id).collect();
        assert_eq!(
            ids,
            [StepId::Home, StepId::AxisTwist, StepId::MeasureMesh, StepId::MeshProfiles, StepId::SaveConfig]
        );
        let detail = detail_of(&setup, &status, StepId::AxisTwist);
        assert_eq!(detail.actions.len(), 1);
        assert_eq!(detail.actions[0].id, ActionId::TwistX);
        assert!(detail.actions[0].confirm, "an abort drops the compensation");
        let Command::SetupScript { script, .. } = &detail.actions[0].command else { panic!() };
        assert_eq!(script, "AXIS_TWIST_COMPENSATION_CALIBRATE AXIS=X");
        assert_eq!(detail.notes, [StepNote::TwistPrerequisites]);
    }

    #[test]
    fn without_axis_twist_config_there_is_no_step() {
        let setup = mesh_setup(CalibrationSetup::default());
        assert!(catalog(&setup, &PrinterStatus::default())[0].steps.iter().all(|step| step.id != StepId::AxisTwist));
    }

    #[test]
    fn a_paused_print_locks_the_twist() {
        let setup = mesh_setup(CalibrationSetup { axis_twist: vec![TwistAxis::Y], ..CalibrationSetup::default() });
        let mut status = PrinterStatus { klippy_state: KlippyState::Ready, ..PrinterStatus::default() };
        status.job.state = PrintState::Paused;
        let detail = detail_of(&setup, &status, StepId::AxisTwist);
        assert_eq!(detail.actions[0].availability, Availability::Locked(CommandError::PrintNeedsPosition));
        let helpers = catalog(&setup, &status);
        let twist = helpers[0].steps.iter().find(|step| step.id == StepId::AxisTwist).unwrap();
        assert_eq!(twist.availability, Availability::Locked(CommandError::PrintNeedsPosition));
    }

    #[test]
    fn adaptive_needs_exclude_object() {
        let plain = mesh_setup(CalibrationSetup::default());
        assert!(detail_of(&plain, &PrinterStatus::default(), StepId::MeasureMesh).actions.is_empty());
        let adaptive = mesh_setup(CalibrationSetup { exclude_object: true, ..CalibrationSetup::default() });
        let detail = detail_of(&adaptive, &PrinterStatus::default(), StepId::MeasureMesh);
        assert_eq!(detail.actions[0].id, ActionId::MeasureAdaptive);
        let Command::SetupScript { script, effect } = &detail.actions[0].command else { panic!() };
        assert_eq!((script.as_str(), *effect), ("BED_MESH_CALIBRATE ADAPTIVE=1", SetupEffect::Moves));
    }

    #[test]
    fn saved_profiles_without_an_active_mesh_are_noted() {
        let setup = mesh_setup(CalibrationSetup::default());
        let mut status = PrinterStatus::default();
        status.calibration.bed_mesh =
            Some(BedMeshState { profiles: vec!["default".into()], ..BedMeshState::default() });
        assert_eq!(detail_of(&setup, &status, StepId::MeshProfiles).notes, [StepNote::ProfileNotLoaded]);
        status.calibration.bed_mesh.as_mut().unwrap().active = "default".into();
        assert!(detail_of(&setup, &status, StepId::MeshProfiles).notes.is_empty());
        status.calibration.bed_mesh = Some(BedMeshState::default());
        assert!(!mesh_profile_not_loaded(&status), "nothing saved, nothing to load");
    }

    #[test]
    fn screws_are_done_when_every_turned_screw_is_under_six_minutes() {
        assert_eq!(screws_level(&[]), None);
        assert_eq!(screws_level(&[screw(true, "00:00"), screw(false, "00:05")]), Some(true));
        assert_eq!(screws_level(&[screw(true, "00:00"), screw(false, "00:06")]), Some(false));
        let setup = Setup {
            calibration: CalibrationSetup { screws_tilt: true, ..CalibrationSetup::default() },
            ..Setup::default()
        };
        let mut status = PrinterStatus::default();
        status.calibration.screws = vec![screw(true, "00:00"), screw(false, "01:15")];
        assert_eq!(detail_of(&setup, &status, StepId::MeasureScrews).notes, [StepNote::ScrewsMeasureAgain]);
    }

    fn eddy_setup(commands: &[&str]) -> Setup {
        Setup {
            probe: true,
            eddy_probe: Some("btt".into()),
            known_commands: commands.iter().map(|command| (*command).to_owned()).collect(),
            ..Setup::default()
        }
    }

    fn eddy_status(table: bool, threshold: bool) -> PrinterStatus {
        let mut eddy = EddyProbe { name: "btt".into(), ..EddyProbe::default() };
        eddy.calibration_points.current = table.then_some(12);
        eddy.tap_threshold.current = threshold.then(|| "0.582".to_owned());
        let mut status = PrinterStatus::default();
        status.calibration.eddy = Some(eddy);
        status
    }

    fn eddy_steps(setup: &Setup, status: &PrinterStatus) -> Vec<StepId> {
        let helpers = catalog(setup, status);
        let eddy = helpers.iter().find(|helper| helper.id == HelperId::EddyProbe).unwrap();
        eddy.steps.iter().map(|step| step.id).collect()
    }

    #[test]
    fn the_console_answer_of_a_step_comes_from_the_macros_of_its_scripts() {
        let mut setup = eddy_setup(&[]);
        setup.z_homes_by_probe = true;
        setup.force_move = true;
        let detail = detail_of(&setup, &eddy_status(false, false), StepId::FirstSetup);
        assert_eq!(detail.script_macros(), ["SET_STEPPER_ENABLE"]);
    }

    #[test]
    fn the_tap_step_hints_when_the_toolhead_is_outside_the_tap_heights() {
        let setup = eddy_setup(&[klipper::EDDY_TAP_CALIBRATE]);
        let mut status = eddy_status(true, false);
        status.motion.live_position[2] = 20.0;
        assert!(detail_of(&setup, &status, StepId::TapThreshold).notes.contains(&StepNote::TapHeightOff));
        status.motion.live_position[2] = 5.0;
        assert!(!detail_of(&setup, &status, StepId::TapThreshold).notes.contains(&StepNote::TapHeightOff));
    }

    fn keys(detail: &StepDetail) -> Vec<ActionId> {
        detail.actions.iter().map(|action| action.id).collect()
    }

    #[test]
    fn the_eddy_steps_follow_klippers_guide_and_tap_and_drift_need_their_commands() {
        let status = eddy_status(true, false);
        let bare = eddy_setup(&[]);
        assert_eq!(eddy_steps(&bare, &status), [StepId::DriveCurrent, StepId::ZHeights, StepId::SaveConfig]);
        let mut full = eddy_setup(&[klipper::EDDY_TAP_CALIBRATE, klipper::DRIFT_CALIBRATE]);
        full.eddy_drift = true;
        assert_eq!(
            eddy_steps(&full, &status),
            [StepId::DriveCurrent, StepId::ZHeights, StepId::TapThreshold, StepId::Drift, StepId::SaveConfig]
        );
        full.eddy_drift = false;
        assert!(!eddy_steps(&full, &status).contains(&StepId::Drift), "no [temperature_probe btt]");
    }

    #[test]
    fn a_probe_that_homes_z_without_z_heights_gets_the_first_setup() {
        let mut setup = eddy_setup(&[]);
        setup.z_homes_by_probe = true;
        let status = eddy_status(false, false);
        assert_eq!(eddy_steps(&setup, &status)[1], StepId::FirstSetup);
        assert!(!eddy_steps(&setup, &eddy_status(true, false)).contains(&StepId::FirstSetup));
        let without = detail_of(&setup, &status, StepId::FirstSetup);
        assert_eq!(keys(&without), [ActionId::HomeXy, ActionId::CentreNozzle]);
        assert_eq!(without.notes, [StepNote::FirstSetupNeedsForceMove]);
        setup.force_move = true;
        let with = detail_of(&setup, &status, StepId::FirstSetup);
        let set_z = with.actions.iter().find(|action| action.id == ActionId::SetZ).unwrap();
        assert!(set_z.confirm);
        let Command::SetupScript { script, .. } = &set_z.command else { panic!() };
        assert_eq!(
            script.lines().collect::<Vec<_>>(),
            ["SET_STEPPER_ENABLE STEPPER=stepper_z", "SET_KINEMATIC_POSITION Z=25"]
        );
    }

    #[test]
    fn z_heights_offer_tap_only_with_a_threshold() {
        let setup = eddy_setup(&[]);
        let paper = detail_of(&setup, &eddy_status(true, false), StepId::ZHeights);
        assert_eq!(keys(&paper), [ActionId::CentreNozzle, ActionId::CentreSensor, ActionId::PaperTest]);
        let tap = detail_of(&setup, &eddy_status(true, true), StepId::ZHeights);
        let Command::SetupScript { script, .. } = &tap.actions[3].command else { panic!() };
        assert_eq!(script, "PROBE_EDDY_CURRENT_CALIBRATE CHIP=btt MANUAL_METHOD=tap");
        assert!(tap.notes.contains(&StepNote::TapRisk));
    }

    #[test]
    fn drift_starts_with_a_target_far_enough_above_the_probe_and_then_waits_for_next() {
        let mut setup = eddy_setup(&[klipper::DRIFT_CALIBRATE]);
        setup.eddy_drift = true;
        setup.drift_max_temp = Some(120.0);
        let mut status = eddy_status(true, false);
        status.calibration.drift_temperature = Some(30.2);
        let detail = detail_of(&setup, &status, StepId::Drift);
        assert_eq!(detail.inputs[0].min, Some(36.0), "3 samples at 2 °C steps");
        assert_eq!(detail.inputs[0].max, Some(120.0));
        assert_eq!(detail.actions[0].availability, Availability::NeedsInput);

        let mut inputs = StepInputs::default();
        let key =
            InputKey { helper: HelperId::EddyProbe, step: StepId::Drift, target: None, input: InputId::DriftTarget };
        inputs.0.insert(key, 70.0);
        let helpers = catalog(&setup, &status);
        let eddy = helpers.iter().find(|helper| helper.id == HelperId::EddyProbe).unwrap();
        let step = eddy.steps.iter().find(|step| step.id == StepId::Drift).unwrap();
        let detail = step_detail(&setup, &status, eddy, step, "", &inputs, &SetupResults::default());
        let Command::SetupScript { script, .. } = &detail.actions[0].command else { panic!() };
        assert_eq!(script, "TEMPERATURE_PROBE_CALIBRATE PROBE=btt TARGET=70");
        assert_eq!(detail.actions[0].availability, Availability::Ready);

        status.calibration.drift_running = true;
        let running = step_detail(&setup, &status, eddy, step, "", &inputs, &SetupResults::default());
        assert_eq!(keys(&running), [ActionId::DriftNext, ActionId::DriftComplete, ActionId::DriftAbort]);
        assert!(running.inputs.is_empty());
    }

    #[test]
    fn action_keys_read_back() {
        for id in ActionId::ALL {
            assert_eq!(ActionId::from_key(id.key()), Some(id));
        }
        for id in InputId::ALL {
            assert_eq!(InputId::from_key(id.key()), Some(id));
        }
    }

    #[test]
    fn an_action_with_a_subject_is_found_by_its_key_and_subject_only() {
        let status = PrinterStatus::default();
        let buzz = |stepper: &str| {
            let script = format!("STEPPER_BUZZ STEPPER={stepper}");
            subject_action(ActionId::Buzz, stepper, script, SetupEffect::Moves, &status)
        };
        let report =
            action(ActionId::PhaseReport, "ENDSTOP_PHASE_CALIBRATE".into(), SetupEffect::Quiet, false, &status);
        let detail =
            StepDetail { actions: vec![buzz("stepper_x"), buzz("stepper_y"), report], ..StepDetail::default() };
        let keys: Vec<String> = detail.actions.iter().map(action_key).collect();
        assert_eq!(keys, ["buzz:stepper_x", "buzz:stepper_y", "phase_report"]);
        for key in &keys {
            assert_eq!(action_key(find_action(&detail, key).unwrap()), *key);
        }
        assert!(find_action(&detail, "buzz").is_none());
        assert!(find_action(&detail, "buzz:stepper_z").is_none());
        assert!(find_action(&detail, "phase_report:stepper_x").is_none());
    }

    #[test]
    fn bed_tilt_and_delta_calibrate_have_their_button_and_notes() {
        let setup = Setup {
            calibration: CalibrationSetup { bed_tilt: true, delta_calibrate: true, ..CalibrationSetup::default() },
            ..Setup::default()
        };
        let mut status = PrinterStatus { klippy_state: KlippyState::Ready, ..PrinterStatus::default() };
        let tilt = detail_of(&setup, &status, StepId::BedTilt);
        assert_eq!(keys(&tilt), [ActionId::BedTilt]);
        assert_eq!(tilt.notes, [StepNote::TiltRedoZOffset]);
        let delta = detail_of(&setup, &status, StepId::DeltaCalibrate);
        let Command::SetupScript { script, effect } = &delta.actions[0].command else { panic!() };
        assert_eq!((script.as_str(), *effect), ("DELTA_CALIBRATE", SetupEffect::Moves));
        assert_eq!(delta.notes, [StepNote::DeltaAfterSave, StepNote::TiltRedoZOffset]);
        status.job.state = PrintState::Paused;
        let locked = detail_of(&setup, &status, StepId::BedTilt);
        assert_eq!(locked.actions[0].availability, Availability::Locked(CommandError::PrintNeedsPosition));
    }
}
