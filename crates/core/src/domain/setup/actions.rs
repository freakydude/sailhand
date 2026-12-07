//! What the open step offers beyond its fixed controls: buttons that send a script, numbers the person enters, values
//! the core works out from them, and short notes on what the step shows. The app only words and draws them.

use super::catalog::{Availability, Helper, HelperId, Step, StepId};
use super::extruder::extruder_detail;
use super::resonance::resonance_detail;
use super::results::SetupResults;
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
    /// The resonance steps.
    QueryAccelerometer,
    AxesNoise,
    ShaperX,
    ShaperY,
}

impl ActionId {
    const ALL: [Self; 26] = [
        Self::TwistX,
        Self::TwistY,
        Self::MeasureAdaptive,
        Self::DriveCurrent,
        Self::CentreNozzle,
        Self::CentreSensor,
        Self::HomeXy,
        Self::SetZ,
        Self::PaperTest,
        Self::TapZHeights,
        Self::TapGuess,
        Self::TapRefine,
        Self::TapVerify,
        Self::DriftStart,
        Self::DriftNext,
        Self::DriftComplete,
        Self::DriftAbort,
        Self::Heat,
        Self::HeatOff,
        Self::Extrude,
        Self::SetRotation,
        Self::SetRotationAgain,
        Self::QueryAccelerometer,
        Self::AxesNoise,
        Self::ShaperX,
        Self::ShaperY,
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
    pub command: Command,
    pub availability: Availability,
    pub confirm: bool,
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
}

impl InputId {
    const ALL: [Self; 4] = [Self::DriftTarget, Self::ExtrudeTemperature, Self::ExtrudeLength, Self::RestToMark];

    pub fn key(self) -> &'static str {
        match self {
            Self::DriftTarget => "drift_target",
            Self::ExtrudeTemperature => "extrude_temperature",
            Self::ExtrudeLength => "extrude_length",
            Self::RestToMark => "rest_to_mark",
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
    /// An axis noise of 1000 or more points at a loose or faulty sensor (`docs/Measuring_Resonances.md` l.433-437).
    NoiseHigh,
    /// The test shakes the machine hard: watch it, the emergency stop at hand, and do not repeat it often
    /// (`docs/Measuring_Resonances.md` l.450-453, l.896-904).
    ShaperRisk,
    /// X and Y are not homed; the test moves to its probe point (`resonance_tester.py` l.321-324).
    HomeFirst,
    /// `max_accel` goes into `[printer]` by hand, not above the suggestion (`docs/Measuring_Resonances.md` l.657-669,
    /// l.866-870).
    MaxAccelByHand,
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
        _ => {}
    }
}

/// The Eddy probe's steps in the order of Klipper's guide.
fn eddy_detail(setup: &Setup, status: &PrinterStatus, step: StepId, inputs: &StepInputs, detail: &mut StepDetail) {
    let Some(chip) = setup.eddy_probe.as_deref() else { return };
    let send = |id, command: Command, confirm| {
        let availability = command.refusal_during_print(status).map_or(Availability::Ready, Availability::Locked);
        StepAction { id, command, availability, confirm }
    };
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
        let script = |command: &str| command.to_owned();
        detail.actions.push(action(
            ActionId::DriftNext,
            script(klipper::DRIFT_NEXT),
            SetupEffect::Moves,
            false,
            status,
        ));
        let complete = script(klipper::DRIFT_COMPLETE);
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
    let command = Command::SetupScript { script, effect };
    let availability = command.refusal_during_print(status).map_or(Availability::Ready, Availability::Locked);
    StepAction { id, command, availability, confirm }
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

/// The action `key` of the open step, if it has it.
pub fn find_action<'a>(detail: &'a StepDetail, key: &str) -> Option<&'a StepAction> {
    let id = ActionId::from_key(key)?;
    detail.actions.iter().find(|action| action.id == id)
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
}
