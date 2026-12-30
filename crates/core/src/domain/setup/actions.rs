//! What the open step offers beyond its fixed controls: buttons that send a script, numbers the person enters, values
//! the core works out from them, and short notes on what the step shows. The app only words and draws them.

use super::catalog::{Availability, Helper, HelperId, Step, StepId};
use super::changer::changer_detail;
use super::eddy::eddy_detail;
use super::endstop_phase::phase_detail;
use super::hardware::hardware_detail;
use super::load_cell::load_cell_detail;
use super::probe::probe_detail;
use super::resonance::resonance_detail;
use super::results::{ResultKey, SetupResults};
use super::rotation::{Measurement, Measurements, RotationChange, Underway, rotation_detail};
use super::z_height::z_height_detail;
use crate::commands::{Command, SetupEffect};
use crate::domain::macro_runs::macro_name;
use crate::sources::PrinterStatus;
use crate::sources::klipper::commands as klipper;
use crate::sources::klipper::{ScrewAdjustment, Setup, TwistAxis};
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
    /// `G28`, then the nozzle over the middle of the bed: 20 mm up for the drive current and the paper test, 5 mm for tap.
    HomeToWorkingHeight,
    HomeToTapHeight,
    /// `SET_KINEMATIC_POSITION` with the top of the Z axis: the whole way down is free, without a known height.
    ReleaseZ,
    /// `SET_KINEMATIC_POSITION Z=25` where the nozzle stands about 20 mm above the bed.
    SetZ,
    /// `G28`, then the printer's own leveling.
    HomeAndLevel,
    /// Writes what the steps left waiting and restarts Klipper.
    SaveConfig,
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
    /// An extruder before it is measured: heat to the entered temperature or switch off.
    Heat,
    HeatOff,
    /// Turns the gear by the entered length; `ExtrudeCold` an extruder below its minimum temperature.
    Extrude,
    ExtrudeCold,
    /// `SET_EXTRUDER_ROTATION_DISTANCE … DISTANCE=` with the worked-out value, or again with the last set one.
    SetRotation,
    SetRotationAgain,
    /// `MMU_CALIBRATE_GEAR`, which also saves the value.
    SaveRotation,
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
    /// The babystep into the configuration: where the Z zero comes from, or, with an Eddy probe set up for tap, into its
    /// table or `tap_z_offset`.
    ApplyOffset,
    ApplyToProbe,
    ApplyToTap,
    /// `BED_TILT_CALIBRATE`, `DELTA_CALIBRATE`.
    BedTilt,
    DeltaCalibrate,
    /// `ENDSTOP_PHASE_CALIBRATE` without a stepper (the report) and with one (subject: the stepper).
    PhaseReport,
    PhaseCalibrate,
    /// Happy Hare: select the gate the commands act on, then the encoder, one or all other gates and the bowden
    /// (automatic, or from filament put in by hand).
    SelectGate,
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
    const ALL: [Self; 67] = all_variants![
        ActionId:
            TwistX, TwistY, MeasureAdaptive, DriveCurrent, CentreNozzle, CentreSensor, HomeXy,
            HomeToWorkingHeight, HomeToTapHeight, ReleaseZ, SetZ, HomeAndLevel, SaveConfig,
            ApplyOffset, ApplyToProbe, ApplyToTap, PaperTest, TapZHeights, TapGuess, TapRefine, TapVerify, DriftStart, DriftNext, DriftComplete,
            DriftAbort, Heat, HeatOff, Extrude, ExtrudeCold, SetRotation, SetRotationAgain, SaveRotation, QueryAccelerometer,
            AxesNoise, ShaperX, ShaperY, QueryEndstops, Buzz, QueryProbe, PinDown, PinUp, TouchMode,
            ProbeAccuracy, ProbePoint, LiftZ, NozzleHere, LoadCellDiagnose, LoadCellCalibrate,
            LoadCellTare, LoadCellGrams, LoadCellAccept, LoadCellAbort, TestTap, BedTilt, DeltaCalibrate,
            PhaseReport, PhaseCalibrate, SelectGate, MeasureEncoder, MeasureGate,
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
            Self::HomeToWorkingHeight => "home_to_working_height",
            Self::HomeToTapHeight => "home_to_tap_height",
            Self::ReleaseZ => "release_z",
            Self::SetZ => "set_z",
            Self::HomeAndLevel => "home_and_level",
            Self::SaveConfig => "save_config",
            Self::PaperTest => "paper_test",
            Self::ApplyOffset => "apply_offset",
            Self::ApplyToProbe => "apply_to_probe",
            Self::ApplyToTap => "apply_to_tap",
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
            Self::ExtrudeCold => "extrude_cold",
            Self::SetRotation => "set_rotation",
            Self::SetRotationAgain => "set_rotation_again",
            Self::SaveRotation => "save_rotation",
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
    /// Where the filament is marked, from the inlet of the gear (mm).
    MarkAt,
    /// The known weight on the load cell for `CALIBRATE GRAMS=` (g).
    LoadGrams,
    /// Slightly less than the bowden length (mm), for a measurement by collision.
    BowdenEstimate,
}

impl InputId {
    const ALL: [Self; 6] = all_variants![
        InputId:
            DriftTarget, ExtrudeTemperature, ExtrudeLength, MarkAt, LoadGrams, BowdenEstimate,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::LoadGrams => "load_grams",
            Self::DriftTarget => "drift_target",
            Self::ExtrudeTemperature => "extrude_temperature",
            Self::ExtrudeLength => "extrude_length",
            Self::MarkAt => "mark_at",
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

/// What was entered and measured while the app runs; not stored.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepInputs {
    pub numbers: BTreeMap<InputKey, f64>,
    /// The rows of the helper Rotation distance, by gear.
    pub measurements: Measurements,
    /// The speed chosen to measure with, for every gear; `None` until one was chosen.
    pub measure_speed: Option<f64>,
    /// What the helper Rotation distance has sent and Klipper has not answered yet.
    pub underway: Option<Underway>,
}

impl StepInputs {
    /// A step has a new result. A saved or set rotation distance ends its measurements: they belong to the old one.
    pub fn result_arrived(&mut self, key: &ResultKey) {
        if let (HelperId::RotationDistance, StepId::Measure, Some(target)) = (key.helper, key.step, &key.target) {
            self.measurements.clear(target);
        }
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
    /// The twist changes what the probe measures at the point of the Z offset (`docs/Axis_Twist_Compensation.md`
    /// l.41-43).
    TwistRedoZOffset,
    /// The paper test's height waits for `SAVE_CONFIG`; Klipper prints with the old one until then.
    PaperTestNotSaved,
    /// Applying the babystep writes over the paper test's height that waits.
    ApplyReplacesPaperTest,
    /// Drive current: the nozzle about 20 mm above the middle of the bed (`docs/Eddy_Probe.md` l.380-384).
    DriveCurrentHeight,
    /// Z homes by the Eddy probe, which has no saved Z heights: bring the nozzle down by hand or with the Z keys
    /// (`docs/Eddy_Probe.md` l.361-412).
    ZCannotHome,
    /// Z counts as homed although nothing measured it: Klipper does not stop the nozzle at the bed.
    ZNotMeasured,
    /// Z homes by saved Z heights; releasing it is only for heights that are wrong.
    ReleaseOnlyIfWrong,
    /// Releasing Z needs `[force_move] enable_force_move: True` (`docs/Eddy_Probe.md` l.375-377).
    ReleaseNeedsForceMove,
    /// The paper test moves Z, which Klipper refuses until Z is homed or set in the step Position.
    PositionFirst,
    /// Klipper reads the value only when it starts.
    SaveToUse,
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
    /// Klipper refuses to extrude below `min_extrude_temp`; `FORCE_MOVE` would, but is not enabled.
    ColdNeedsHeat,
    /// Klipper refuses to extrude more at once than `max_extrude_only_distance`.
    LengthOverLimit,
    /// The length lies outside the range of the entry field.
    LengthOutOfRange,
    /// The mark lies within the length: it would run through the gear.
    MarkWithinLength,
    /// The mark lies beyond the range of the entry field.
    MarkTooFar,
    /// Another gear is being measured, or its value taken.
    OtherGearRuns,
    /// The filament is loaded: neither Happy Hare nor AFC refuses, and pushes it on into the extruder.
    MovePushesOn,
    /// The flow factor (`M221`) scales the extruded length (`gcode_move.py` l.143, l.202).
    FlowFactorNotNormal,
    /// Mark the filament at the entered distance before the gear's inlet, then extrude
    /// (`docs/Rotation_Distance.md` l.55-63).
    MarkFilament,
    /// It takes effect at once; `SAVE_CONFIG` does not keep it and a restart takes the configured value again: copy the
    /// line into the configuration (`extruder.py` l.111-131, `docs/G-Codes.md` l.485).
    RotationNotSaved,
    /// Nothing but the configuration takes the value (AFC).
    RotationIntoConfig,
    /// The encoder does not differ from the tape here as in the other rows: misread, or the filament slipped.
    EncoderStandsOut,
    /// The encoder was calibrated against the gear's old value.
    CalibrateEncoderNext,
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
    /// The measurements of the open gear, the oldest first, and the ids of those the encoder disagrees with.
    pub measurements: Vec<Measurement>,
    pub standing_out: Vec<u32>,
    /// The speed to measure with; `None` where the gear offers no choice.
    pub speed: Option<f64>,
    pub rotation: Option<RotationChange>,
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
        HelperId::EddyProbe => eddy_detail(setup, status, helper, step, inputs, &mut detail),
        HelperId::RotationDistance => rotation_detail(setup, status, step.id, target, inputs, results, &mut detail),
        HelperId::Resonances => resonance_detail(setup, status, step.id, results, &mut detail),
        HelperId::HardwareCheck => hardware_detail(setup, status, step.id, &mut detail),
        HelperId::Probe => probe_detail(setup, status, step.id, results, &mut detail),
        HelperId::LoadCell => load_cell_detail(status, step.id, target, inputs, &mut detail),
        HelperId::FilamentChanger => changer_detail(status, step.id, target, inputs, results, &mut detail),
        HelperId::EndstopPhase => phase_detail(setup, status, step.id, results, &mut detail),
        HelperId::ZHeight => z_height_detail(setup, status, helper, step, results, &mut detail),
        _ => other_detail(setup, status, helper, step, &mut detail),
    }
    detail
}

fn other_detail(setup: &Setup, status: &PrinterStatus, helper: &Helper, step: &Step, detail: &mut StepDetail) {
    match (helper.id, step.id) {
        (HelperId::BedMesh, StepId::AxisTwist) => {
            for axis in &setup.calibration.axis_twist {
                let id = match axis {
                    TwistAxis::X => ActionId::TwistX,
                    TwistAxis::Y => ActionId::TwistY,
                };
                let script = format!("{} AXIS={}", klipper::AXIS_TWIST_CALIBRATE, axis.letter());
                detail.actions.push(action(id, script, SetupEffect::Moves, true, status));
            }
            detail.notes.extend([StepNote::TwistPrerequisites, StepNote::TwistRedoZOffset]);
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
            detail.notes.push(StepNote::TiltRedoZOffset);
            if helper.pending {
                offer_save_config(helper, step, status, detail);
            } else {
                detail.notes.push(StepNote::DeltaAfterSave);
            }
        }
        _ => {}
    }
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

/// `SAVE_CONFIG` at the step that found something, as Klipper reads the value only when it starts.
pub(super) fn offer_save_config(helper: &Helper, step: &Step, status: &PrinterStatus, detail: &mut StepDetail) {
    if !helper.pending {
        return;
    }
    detail.actions.push(command_action(ActionId::SaveConfig, Command::SaveConfig, true, status));
    // A step that says more about the waiting value already does not need the general note.
    let explained = [StepNote::PaperTestNotSaved, StepNote::ApplyReplacesPaperTest];
    if step.availability == Availability::Ready && !detail.notes.iter().any(|note| explained.contains(note)) {
        detail.notes.push(StepNote::SaveToUse);
    }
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
    use crate::sources::klipper::{BedMeshState, CalibrationSetup, KlippyState, PendingSection, PrintState};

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
        assert_eq!(detail.notes, [StepNote::TwistPrerequisites, StepNote::TwistRedoZOffset]);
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

    fn keys(detail: &StepDetail) -> Vec<ActionId> {
        detail.actions.iter().map(|action| action.id).collect()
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
        assert_eq!(delta.notes, [StepNote::TiltRedoZOffset, StepNote::DeltaAfterSave]);
        let options = Some(vec![("delta_radius".to_owned(), "140.1".to_owned())]);
        status.calibration.pending = vec![PendingSection { section: "printer".into(), options }];
        let measured = detail_of(&setup, &status, StepId::DeltaCalibrate);
        assert_eq!(keys(&measured), [ActionId::DeltaCalibrate, ActionId::SaveConfig]);
        assert_eq!(measured.notes, [StepNote::TiltRedoZOffset, StepNote::SaveToUse]);
        status.job.state = PrintState::Paused;
        let locked = detail_of(&setup, &status, StepId::BedTilt);
        assert_eq!(locked.actions[0].availability, Availability::Locked(CommandError::PrintNeedsPosition));
    }
}
