//! What each helper offers on this printer: its steps in order, whether a print locks a step, and the macro that
//! stands in for a Klipper command.

use super::super::pid_tuning::tunable_heaters;
use super::changer;
use super::eddy;
use super::pending::pending_steps;
use crate::commands::{Command, CommandError, SetupEffect};
use crate::sources::PrinterStatus;
use crate::sources::afc;
use crate::sources::happy_hare::commands as mmu;
use crate::sources::klipper::Leveling;
use crate::sources::klipper::Setup;
use crate::sources::klipper::ZReference;
use crate::sources::klipper::commands as klipper;
use crate::sources::klipper::is_load_cell_probe;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum HelperId {
    Heaters,
    ZHeight,
    EddyProbe,
    Leveling,
    BedMesh,
    Extruder,
    Resonances,
    HardwareCheck,
    Probe,
    LoadCell,
    EndstopPhase,
    /// Happy Hare's gates or AFC's lanes.
    FilamentChanger,
}

impl HelperId {
    const ALL: [Self; 12] = all_variants![
        HelperId:
            ZHeight, EddyProbe, Leveling, BedMesh, Heaters, Extruder, Resonances, HardwareCheck, Probe,
            LoadCell, EndstopPhase, FilamentChanger,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::ZHeight => "z_height",
            Self::EddyProbe => "eddy_probe",
            Self::Leveling => "leveling",
            Self::BedMesh => "bed_mesh",
            Self::Heaters => "heaters",
            Self::Extruder => "extruder",
            Self::Resonances => "resonances",
            Self::HardwareCheck => "hardware_check",
            Self::Probe => "probe",
            Self::LoadCell => "load_cell",
            Self::EndstopPhase => "endstop_phase",
            Self::FilamentChanger => "filament_changer",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|helper| helper.key() == key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum StepId {
    Home,
    PaperTest,
    /// The probe's `z_offset` where a Z endstop sets the zero.
    ProbePaperTest,
    FirstLayer,
    ApplyOffset,
    Position,
    DriveCurrent,
    ZHeights,
    TapThreshold,
    Drift,
    Level,
    MeasureScrews,
    AxisTwist,
    AdjustScrews,
    MeasureMesh,
    MeshProfiles,
    Tune,
    Heat,
    Extrude,
    RotationDistance,
    Accelerometer,
    Shaper,
    SaveConfig,
    Endstops,
    Steppers,
    ProbeCheck,
    ProbeAccuracy,
    ProbeOffset,
    Diagnose,
    Calibrate,
    TestTap,
    BedTilt,
    DeltaCalibrate,
    PhaseReport,
    PhaseCalibrate,
    /// The changer's steps; `BowdenLength` is Happy Hare's and AFC's.
    FilamentMove,
    GearDistance,
    EncoderResolution,
    OtherGates,
    LaneLength,
    BowdenLength,
    Td1Length,
}

impl StepId {
    const ALL: [Self; 42] = all_variants![
        StepId:
            Home, PaperTest, ProbePaperTest, FirstLayer, ApplyOffset, Position, DriveCurrent, ZHeights, TapThreshold,
            Drift, Level, MeasureScrews, AxisTwist, AdjustScrews, MeasureMesh, MeshProfiles, Tune, Heat,
            Extrude, RotationDistance, Accelerometer, Shaper, SaveConfig, Endstops, Steppers, ProbeCheck,
            ProbeAccuracy, ProbeOffset, Diagnose, Calibrate, TestTap, BedTilt, DeltaCalibrate,
            PhaseReport, PhaseCalibrate, FilamentMove, GearDistance, EncoderResolution, OtherGates,
            LaneLength, BowdenLength, Td1Length,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::PaperTest => "paper_test",
            Self::ProbePaperTest => "probe_paper_test",
            Self::FirstLayer => "first_layer",
            Self::ApplyOffset => "apply_offset",
            Self::DriveCurrent => "drive_current",
            Self::Position => "position",
            Self::ZHeights => "z_heights",
            Self::TapThreshold => "tap_threshold",
            Self::Drift => "drift",
            Self::Level => "level",
            Self::MeasureScrews => "measure_screws",
            Self::AxisTwist => "axis_twist",
            Self::AdjustScrews => "adjust_screws",
            Self::MeasureMesh => "measure_mesh",
            Self::MeshProfiles => "mesh_profiles",
            Self::Tune => "tune",
            Self::Heat => "heat",
            Self::Extrude => "extrude",
            Self::RotationDistance => "rotation_distance",
            Self::Accelerometer => "accelerometer",
            Self::Shaper => "shaper",
            Self::SaveConfig => "save_config",
            Self::Endstops => "endstops",
            Self::Steppers => "steppers",
            Self::ProbeCheck => "probe_check",
            Self::ProbeAccuracy => "probe_accuracy",
            Self::ProbeOffset => "probe_offset",
            Self::Diagnose => "diagnose",
            Self::Calibrate => "calibrate",
            Self::TestTap => "test_tap",
            Self::BedTilt => "bed_tilt",
            Self::DeltaCalibrate => "delta_calibrate",
            Self::PhaseReport => "phase_report",
            Self::PhaseCalibrate => "phase_calibrate",
            Self::FilamentMove => "filament_move",
            Self::GearDistance => "gear_distance",
            Self::EncoderResolution => "encoder_resolution",
            Self::OtherGates => "other_gates",
            Self::LaneLength => "lane_length",
            Self::BowdenLength => "bowden_length",
            Self::Td1Length => "td1_length",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|step| step.key() == key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Hardware,
    Probe,
    Bed,
}

/// How a step runs: one command, a Klipper mode the dialog guides, a long run, `SAVE_CONFIG`, only looking, or a
/// value adjusted live (the babystep while the first layer prints).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepKind {
    Command,
    Mode,
    Run,
    Save,
    View,
    Live,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Availability {
    Ready,
    Locked(CommandError),
    /// A value the step needs is not entered or out of range.
    NeedsInput,
    /// The state of the printer rules it out; a note of the step says why.
    Blocked,
    /// An earlier step must be done first.
    Needs(Prerequisite),
}

/// What a step builds on: Klipper reads these values only when it starts, so a new one counts after `SAVE_CONFIG`
/// (`ldc1612.py` l.39, `probe_eddy_current.py` l.38).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prerequisite {
    /// A new drive current waits for `SAVE_CONFIG`; heights measured with the old one would not fit it.
    SavedDriveCurrent,
    /// New Z heights wait for `SAVE_CONFIG`.
    SavedZHeights,
    /// There are no Z heights at all.
    ZHeights,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub id: StepId,
    pub kind: StepKind,
    pub availability: Availability,
    /// The Klipper command the step sends; empty for a step that only looks.
    pub builtin: &'static str,
    /// Set when a macro of the printer replaces `builtin` (`rename_existing`).
    pub macro_hint: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Helper {
    pub id: HelperId,
    pub group: Group,
    /// What the helper is run for (heaters); empty if there is only the printer.
    pub targets: Vec<String>,
    pub steps: Vec<Step>,
    /// `SAVE_CONFIG` has a value of this helper waiting.
    pub pending: bool,
}

/// The helpers this printer has, Hardware first, with the steps it can run now or after the print.
pub fn catalog(setup: &Setup, status: &PrinterStatus) -> Vec<Helper> {
    let targets = tunable_heaters(status);
    let waiting = pending_steps(setup, status);
    let mut helpers = Vec::new();
    let mut add = |id, group, targets: Vec<String>, steps: Vec<(StepId, StepKind)>| {
        let steps = steps.into_iter().map(|(step, kind)| build_step(step, kind, setup, status, &targets)).collect();
        let pending = waiting.iter().any(|step| step.key.helper == id);
        helpers.push(Helper { id, group, targets, steps, pending });
    };
    use StepId::*;
    use StepKind::*;
    // Klipper's checks come before tuning the heaters (`docs/Config_checks.md` l.59-112 before l.125-146).
    let hardware = hardware_steps(setup);
    if !hardware.is_empty() {
        add(HelperId::HardwareCheck, Group::Hardware, Vec::new(), hardware);
    }
    if !targets.is_empty() {
        add(HelperId::Heaters, Group::Hardware, targets.clone(), vec![(Tune, Run), (SaveConfig, Save)]);
    }
    // Only Klipper's extruders; the gear of an MMU is its own (Block B).
    let extruders: Vec<String> = setup.extruders.iter().map(|extruder| extruder.name.clone()).collect();
    if !extruders.is_empty() {
        add(
            HelperId::Extruder,
            Group::Hardware,
            extruders,
            vec![(Heat, Command), (Extrude, Command), (RotationDistance, Command)],
        );
    }
    // Happy Hare and AFC keep what they measure in their own files: no `SAVE_CONFIG`.
    let changer_steps = changer::steps(setup, status);
    let changer_targets = changer::targets(status);
    if !changer_steps.is_empty() && !changer_targets.is_empty() {
        add(HelperId::FilamentChanger, Group::Hardware, changer_targets, changer_steps);
    }
    if setup.calibration.endstop_phase {
        // Home several times, look at the phases, keep those of the chosen steppers (`docs/Endstop_Phase.md` l.47-72).
        let steps = vec![(Home, Command), (PhaseReport, Command), (PhaseCalibrate, Command), (SaveConfig, Save)];
        add(HelperId::EndstopPhase, Group::Hardware, Vec::new(), steps);
    }
    if setup.resonance_tester {
        // Klipper's order: query, noise, then calibrate (`docs/Measuring_Resonances.md` l.406-445).
        let steps = vec![(Home, Command), (Accelerometer, Command), (Shaper, Run), (SaveConfig, Save)];
        add(HelperId::Resonances, Group::Hardware, Vec::new(), steps);
    }
    // The load cell before probing with it (`docs/Load_Cell.md` l.247-262), the probe's X/Y offset before its Z offset
    // (`docs/Probe_Calibrate.md` l.7-44).
    if !setup.load_cells.is_empty() {
        add(HelperId::LoadCell, Group::Probe, setup.load_cells.clone(), load_cell_steps(setup));
    }
    // An Eddy probe measures nothing before its own setup.
    if setup.eddy_probe.is_some() {
        add(HelperId::EddyProbe, Group::Probe, Vec::new(), eddy::steps(setup));
    }
    if setup.probe || setup.probe_kind.is_some() {
        add(HelperId::Probe, Group::Probe, Vec::new(), probe_steps(setup));
    }
    if let Some(reference) = setup.z_reference() {
        // An Eddy probe registers no `PROBE_CALIBRATE`; its paper test is part of the Eddy probe helper.
        let mut steps =
            if reference == ZReference::Eddy { Vec::new() } else { vec![(Home, Command), (PaperTest, Mode)] };
        if setup.probe_beside_endstop() {
            steps.push((ProbePaperTest, Mode));
        }
        // Each step saves its own value: the first layer needs the paper test's in use.
        steps.extend([(FirstLayer, Live), (ApplyOffset, Command)]);
        add(HelperId::ZHeight, Group::Probe, Vec::new(), steps);
    }
    let leveling = leveling_steps(setup);
    if !leveling.is_empty() {
        add(HelperId::Leveling, Group::Bed, Vec::new(), leveling);
    }
    if setup.calibration.bed_mesh {
        // Klipper's order: the twist before the mesh (`docs/Axis_Twist_Compensation.md` l.24-54).
        let mut steps = vec![(Home, Command)];
        if !setup.calibration.axis_twist.is_empty() {
            steps.push((AxisTwist, Mode));
        }
        steps.extend([(MeasureMesh, Command), (MeshProfiles, View), (SaveConfig, Save)]);
        add(HelperId::BedMesh, Group::Bed, Vec::new(), steps);
    }
    helpers
}

/// Only what the printer has: endstops, steppers, a probe that answers `QUERY_PROBE`, accelerometers.
fn hardware_steps(setup: &Setup) -> Vec<(StepId, StepKind)> {
    let probe_answers = setup.probe_kind.is_some_and(|kind| kind.answers_query());
    [
        (StepId::Endstops, setup.endstops),
        (StepId::Steppers, !setup.steppers.is_empty()),
        (StepId::ProbeCheck, probe_answers),
        (StepId::Accelerometer, !setup.accelerometers.is_empty()),
    ]
    .into_iter()
    .filter(|(_, present)| *present)
    .map(|(step, _)| (step, StepKind::Command))
    .collect()
}

/// `PROBE_ACCURACY` comes with every probe, the Eddy probe's too (`probe.py` l.62 loads `probe_accuracy.py` for the
/// command helper, `probe_eddy_current.py` l.1055-1056);
/// the offset steps only where Klipper's guide measures one with a mark.
fn probe_steps(setup: &Setup) -> Vec<(StepId, StepKind)> {
    let mut steps = vec![(StepId::Home, StepKind::Command)];
    if setup.probe_kind.is_some_and(|kind| kind.has_xy_offset()) {
        steps.push((StepId::ProbeOffset, StepKind::Command));
    }
    steps.push((StepId::ProbeAccuracy, StepKind::Command));
    steps
}

/// Diagnose, calibrate, then tap (`docs/Load_Cell.md` l.13-60, l.247-268); the tap only with the load cell probe.
fn load_cell_steps(setup: &Setup) -> Vec<(StepId, StepKind)> {
    let mut steps = vec![(StepId::Diagnose, StepKind::Command), (StepId::Calibrate, StepKind::Mode)];
    if setup.load_cells.iter().any(|section| is_load_cell_probe(section)) {
        steps.push((StepId::TestTap, StepKind::Command));
    }
    steps.push((StepId::SaveConfig, StepKind::Save));
    steps
}

/// The screws first, then the tilt the configuration compensates; `SAVE_CONFIG` only for what keeps a value there
/// (`bed_tilt.py` l.41-44, `kinematics/delta.py` l.220-228).
fn leveling_steps(setup: &Setup) -> Vec<(StepId, StepKind)> {
    let calibration = &setup.calibration;
    let present = [
        (StepId::Level, StepKind::Command, setup.leveling.is_some()),
        (StepId::MeasureScrews, StepKind::Command, calibration.screws_tilt),
        (StepId::AdjustScrews, StepKind::Mode, calibration.bed_screws),
        (StepId::BedTilt, StepKind::Command, calibration.bed_tilt),
        (StepId::DeltaCalibrate, StepKind::Command, calibration.delta_calibrate),
    ];
    let mut steps: Vec<(StepId, StepKind)> =
        present.into_iter().filter(|(_, _, present)| *present).map(|(step, kind, _)| (step, kind)).collect();
    if steps.is_empty() {
        return steps;
    }
    steps.insert(0, (StepId::Home, StepKind::Command));
    if calibration.bed_tilt || calibration.delta_calibrate {
        steps.push((StepId::SaveConfig, StepKind::Save));
    }
    steps
}

fn build_step(id: StepId, kind: StepKind, setup: &Setup, status: &PrinterStatus, targets: &[String]) -> Step {
    let builtin = builtin_of(id, setup, status);
    let availability = match command_of(id, targets) {
        Some(command) => command.refusal_during_print(status).map_or(Availability::Ready, Availability::Locked),
        None => Availability::Ready,
    };
    let availability = match eddy::prerequisite(id, status) {
        Some(missing) if availability == Availability::Ready => Availability::Needs(missing),
        _ => availability,
    };
    let macro_hint = (!builtin.is_empty() && setup.renamed_builtins.contains(builtin)).then(|| builtin.to_owned());
    Step { id, kind, availability, builtin, macro_hint }
}

/// The command the step sends first, to ask what a print allows; `None` for a step that only looks.
fn command_of(step: StepId, targets: &[String]) -> Option<Command> {
    let scripts = |effect| Command::SetupScript { script: String::new(), effect };
    Some(match step {
        StepId::Endstops | StepId::ProbeCheck | StepId::PhaseReport | StepId::PhaseCalibrate => {
            scripts(SetupEffect::Quiet)
        }
        StepId::Steppers | StepId::ProbeAccuracy | StepId::ProbeOffset | StepId::BedTilt | StepId::DeltaCalibrate => {
            scripts(SetupEffect::Moves)
        }
        // Each holds Klipper's G-code while it samples: 10 s, about 1 s, up to 30 s a tap (`load_cell.py` l.112-115,
        // l.467-470, `load_cell_probe.py` l.380-385, l.638-646).
        StepId::Diagnose | StepId::Calibrate | StepId::TestTap => scripts(SetupEffect::Heats),
        StepId::Home => Command::Home { x: true, y: true, z: true },
        StepId::PaperTest => Command::CalibrateZ,
        StepId::ProbePaperTest => Command::ProbeCalibrate,
        StepId::ApplyOffset => Command::ApplyZOffset,
        StepId::Level => Command::Level,
        StepId::MeasureScrews => Command::CalculateScrewsTilt,
        StepId::AdjustScrews => Command::AdjustBedScrews,
        StepId::MeasureMesh => Command::CalibrateBedMesh,
        StepId::AxisTwist => {
            Command::SetupScript { script: klipper::AXIS_TWIST_CALIBRATE.into(), effect: SetupEffect::Moves }
        }
        StepId::Tune => Command::PidCalibrate { heater: targets.first().cloned().unwrap_or_default(), target: 0.0 },
        StepId::SaveConfig => Command::SaveConfig,
        StepId::Heat => Command::SetupScript { script: String::new(), effect: SetupEffect::Heats },
        // The changer moves only filament: open in a pause, where it can save a print after a failed load.
        StepId::Extrude
        | StepId::FilamentMove
        | StepId::GearDistance
        | StepId::EncoderResolution
        | StepId::OtherGates
        | StepId::LaneLength
        | StepId::BowdenLength
        | StepId::Td1Length => scripts(SetupEffect::Extrudes),
        // A new rotation distance would change the rest of a paused print.
        StepId::RotationDistance => Command::SetupScript { script: String::new(), effect: SetupEffect::Heats },
        StepId::Accelerometer => Command::SetupScript { script: String::new(), effect: SetupEffect::Heats },
        StepId::Shaper => Command::SetupScript { script: String::new(), effect: SetupEffect::Moves },
        StepId::DriveCurrent => Command::CalibrateEddyDriveCurrent,
        StepId::Position | StepId::ZHeights | StepId::TapThreshold | StepId::Drift => {
            Command::SetupScript { script: String::new(), effect: SetupEffect::Moves }
        }
        // Only opens the list; what it sends is locked there. The babystep is Tune's, open in a print.
        StepId::MeshProfiles | StepId::FirstLayer => return None,
    })
}

fn builtin_of(step: StepId, setup: &Setup, status: &PrinterStatus) -> &'static str {
    match step {
        StepId::FilamentMove => mmu::TEST_MOVE,
        StepId::GearDistance => mmu::CALIBRATE_GEAR,
        StepId::EncoderResolution => mmu::CALIBRATE_ENCODER,
        StepId::OtherGates => mmu::CALIBRATE_GATE,
        StepId::BowdenLength if status.happy_hare().is_some() => mmu::CALIBRATE_BOWDEN,
        StepId::BowdenLength | StepId::LaneLength | StepId::Td1Length => afc::CALIBRATE,
        StepId::Home => klipper::HOME,
        StepId::PaperTest if setup.z_reference() == Some(ZReference::Probe) => klipper::PROBE_CALIBRATE,
        StepId::PaperTest => klipper::Z_ENDSTOP_CALIBRATE,
        StepId::ProbePaperTest => klipper::PROBE_CALIBRATE,
        StepId::FirstLayer => klipper::SET_GCODE_OFFSET,
        StepId::ApplyOffset if setup.z_reference() == Some(ZReference::Endstop) => klipper::APPLY_Z_OFFSET_TO_ENDSTOP,
        StepId::ApplyOffset => klipper::APPLY_Z_OFFSET_TO_PROBE,
        StepId::DriveCurrent => klipper::EDDY_DRIVE_CURRENT,
        StepId::ZHeights => klipper::EDDY_CALIBRATE,
        StepId::TapThreshold => klipper::EDDY_TAP_CALIBRATE,
        StepId::Drift => klipper::DRIFT_CALIBRATE,
        StepId::Position => "",
        StepId::Level if setup.leveling == Some(Leveling::QuadGantry) => klipper::QUAD_GANTRY_LEVEL,
        StepId::Level => klipper::Z_TILT_ADJUST,
        StepId::MeasureScrews => klipper::SCREWS_TILT_CALCULATE,
        StepId::AdjustScrews => klipper::BED_SCREWS_ADJUST,
        StepId::MeasureMesh => klipper::BED_MESH_CALIBRATE,
        StepId::AxisTwist => klipper::AXIS_TWIST_CALIBRATE,
        StepId::Tune => klipper::PID_CALIBRATE,
        StepId::SaveConfig => klipper::SAVE_CONFIG,
        StepId::RotationDistance => klipper::ROTATION_DISTANCE,
        StepId::Accelerometer => klipper::ACCELEROMETER_QUERY,
        StepId::Shaper => klipper::SHAPER_CALIBRATE,
        StepId::Endstops => klipper::QUERY_ENDSTOPS,
        StepId::Steppers => klipper::STEPPER_BUZZ,
        StepId::ProbeCheck => klipper::QUERY_PROBE,
        StepId::ProbeAccuracy => klipper::PROBE_ACCURACY,
        StepId::ProbeOffset => klipper::PROBE,
        StepId::Diagnose => klipper::LOAD_CELL_DIAGNOSTIC,
        StepId::Calibrate => klipper::LOAD_CELL_CALIBRATE,
        StepId::TestTap => klipper::LOAD_CELL_TEST_TAP,
        StepId::BedTilt => klipper::BED_TILT_CALIBRATE,
        StepId::DeltaCalibrate => klipper::DELTA_CALIBRATE,
        StepId::PhaseReport | StepId::PhaseCalibrate => klipper::ENDSTOP_PHASE_CALIBRATE,
        StepId::MeshProfiles | StepId::Heat | StepId::Extrude => "",
    }
}

/// Whether there is a babystep to apply: Klipper answers "Nothing to do" to 0 (`manual_probe.py` l.123,
/// `probe_eddy_current.py` l.319) and checks no print.
pub fn can_apply_z_offset(status: &PrinterStatus) -> bool {
    status.motion.homing_origin[2] != 0.0
}

/// Whether an Eddy probe sets the Z zero and is set up for `tap` probes (`tap_threshold` in its file): the babystep
/// can then go to its correction `tap_z_offset` beside the `calibrate` table.
pub fn offers_tap_offset(setup: &Setup, status: &PrinterStatus) -> bool {
    setup.z_reference() == Some(ZReference::Eddy)
        && status.calibration.eddy.as_ref().is_some_and(|eddy| eddy.tap_threshold.current.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::klipper::{
        CalibrationSetup, EddyProbe, Heater, KlippyState, PendingSection, PidValues, PrintState, ProbeKind,
    };

    fn setup_with(calibration: CalibrationSetup) -> Setup {
        Setup { calibration, ..Setup::default() }
    }

    fn steps_of(helper: &Helper) -> Vec<StepId> {
        helper.steps.iter().map(|step| step.id).collect()
    }

    fn helper_of(helpers: &[Helper], id: HelperId) -> &Helper {
        helpers.iter().find(|helper| helper.id == id).unwrap()
    }

    fn ids_of(helpers: &[Helper]) -> Vec<HelperId> {
        helpers.iter().map(|helper| helper.id).collect()
    }

    fn pending(section: &str, options: &[(&str, &str)]) -> PendingSection {
        let options = options.iter().map(|(option, value)| ((*option).to_owned(), (*value).to_owned())).collect();
        PendingSection { section: section.into(), options: Some(options) }
    }

    #[test]
    fn helper_and_step_keys_read_back() {
        for id in HelperId::ALL {
            assert_eq!(HelperId::from_key(id.key()), Some(id));
        }
        for id in StepId::ALL {
            assert_eq!(StepId::from_key(id.key()), Some(id));
        }
    }

    #[test]
    fn the_hardware_check_comes_first_with_only_what_the_printer_has() {
        let setup = Setup {
            endstops: true,
            steppers: vec!["stepper_x".into()],
            accelerometers: vec!["adxl345".into()],
            probe_kind: Some(ProbeKind::LoadCell),
            ..Setup::default()
        };
        let status = PrinterStatus { heaters: vec![tunable("extruder")], ..PrinterStatus::default() };
        let helpers = catalog(&setup, &status);
        assert_eq!(helpers[0].id, HelperId::HardwareCheck);
        assert_eq!(helpers[0].group, Group::Hardware);
        assert_eq!(
            steps_of(&helpers[0]),
            [StepId::Endstops, StepId::Steppers, StepId::Accelerometer],
            "no QUERY_PROBE"
        );
        assert_eq!(helpers[1].id, HelperId::Heaters);
        let bltouch = Setup { probe_kind: Some(ProbeKind::BlTouch), ..Setup::default() };
        let helpers = catalog(&bltouch, &PrinterStatus::default());
        assert_eq!(steps_of(helper_of(&helpers, HelperId::HardwareCheck)), [StepId::ProbeCheck]);
        assert!(catalog(&Setup::default(), &PrinterStatus::default()).is_empty());
    }

    #[test]
    fn a_print_locks_buzzing_and_the_load_cell_but_not_the_endstop_query() {
        let setup = Setup {
            endstops: true,
            steppers: vec!["stepper_x".into()],
            load_cells: vec!["load_cell".into()],
            ..Setup::default()
        };
        let helpers = catalog(&setup, &printing(PrintState::Printing));
        let availability = |helper, step| {
            helper_of(&helpers, helper)
                .steps
                .iter()
                .find(|candidate| candidate.id == step)
                .unwrap()
                .availability
                .clone()
        };
        assert_eq!(availability(HelperId::HardwareCheck, StepId::Endstops), Availability::Ready);
        assert_eq!(
            availability(HelperId::HardwareCheck, StepId::Steppers),
            Availability::Locked(CommandError::PrintMovesMachine)
        );
        assert_eq!(
            availability(HelperId::LoadCell, StepId::Diagnose),
            Availability::Locked(CommandError::PrintRunning)
        );
    }

    #[test]
    fn the_load_cell_and_the_probe_come_before_z_height_and_only_a_marked_probe_measures_its_offset() {
        let setup = Setup {
            probe: true,
            probe_kind: Some(ProbeKind::BlTouch),
            calibration: CalibrationSetup { bed_mesh: true, ..CalibrationSetup::default() },
            ..Setup::default()
        };
        let helpers = catalog(&setup, &PrinterStatus::default());
        assert_eq!(ids_of(&helpers), [HelperId::HardwareCheck, HelperId::Probe, HelperId::ZHeight, HelperId::BedMesh]);
        let probe = helper_of(&helpers, HelperId::Probe);
        assert_eq!(probe.group, Group::Probe);
        assert_eq!(steps_of(probe), [StepId::Home, StepId::ProbeOffset, StepId::ProbeAccuracy]);

        let load_cell_probe = Setup {
            probe: true,
            probe_kind: Some(ProbeKind::LoadCell),
            load_cells: vec!["load_cell scale".into(), "load_cell_probe".into()],
            ..Setup::default()
        };
        let helpers = catalog(&load_cell_probe, &PrinterStatus::default());
        assert_eq!(ids_of(&helpers), [HelperId::LoadCell, HelperId::Probe, HelperId::ZHeight]);
        let load_cell = &helpers[0];
        assert_eq!(load_cell.targets, ["load_cell scale", "load_cell_probe"]);
        assert_eq!(steps_of(load_cell), [StepId::Diagnose, StepId::Calibrate, StepId::TestTap, StepId::SaveConfig]);
        assert_eq!(steps_of(&helpers[1]), [StepId::Home, StepId::ProbeAccuracy]);
        let scale = Setup { load_cells: vec!["load_cell".into()], ..Setup::default() };
        let helpers = catalog(&scale, &PrinterStatus::default());
        assert_eq!(steps_of(&helpers[0]), [StepId::Diagnose, StepId::Calibrate, StepId::SaveConfig]);
    }

    #[test]
    fn a_load_cell_calibration_is_pending_for_the_load_cell_not_for_z_height() {
        let setup = Setup {
            probe: true,
            probe_kind: Some(ProbeKind::LoadCell),
            load_cells: vec!["load_cell_probe".into()],
            ..Setup::default()
        };
        let mut status = PrinterStatus::default();
        let calibrated = [("counts_per_gram", "73.03979"), ("reference_tare_counts", "-59803108")];
        status.calibration.pending = vec![pending("load_cell_probe", &calibrated)];
        let pending_ids = |status: &PrinterStatus| -> Vec<HelperId> {
            catalog(&setup, status).iter().filter(|helper| helper.pending).map(|helper| helper.id).collect()
        };
        assert_eq!(pending_ids(&status), [HelperId::LoadCell]);
        status.calibration.pending = vec![pending("load_cell_probe", &[calibrated[0], ("z_offset", "-0.100")])];
        assert_eq!(pending_ids(&status), [HelperId::LoadCell, HelperId::ZHeight]);
    }

    #[test]
    fn leveling_adds_bed_tilt_and_delta_after_the_screws_and_saves_them() {
        let setup = setup_with(CalibrationSetup {
            screws_tilt: true,
            bed_tilt: true,
            delta_calibrate: true,
            ..CalibrationSetup::default()
        });
        let helpers = catalog(&setup, &PrinterStatus::default());
        assert_eq!(
            steps_of(&helpers[0]),
            [StepId::Home, StepId::MeasureScrews, StepId::BedTilt, StepId::DeltaCalibrate, StepId::SaveConfig]
        );
        assert_eq!(helpers[0].steps[2].builtin, "BED_TILT_CALIBRATE");
        let screws_only = setup_with(CalibrationSetup { screws_tilt: true, ..CalibrationSetup::default() });
        assert!(!steps_of(&catalog(&screws_only, &PrinterStatus::default())[0]).contains(&StepId::SaveConfig));

        let delta = setup_with(CalibrationSetup { delta_calibrate: true, ..CalibrationSetup::default() });
        let mut status = PrinterStatus::default();
        status.calibration.pending = vec![pending("printer", &[("delta_radius", "174.2")])];
        assert!(catalog(&delta, &status)[0].pending);
        status.calibration.pending = vec![pending("printer", &[("max_accel", "3000")])];
        assert!(!catalog(&delta, &status)[0].pending);
    }

    #[test]
    fn endstop_phase_has_its_own_steps_and_pending_sections() {
        let setup = setup_with(CalibrationSetup { endstop_phase: true, ..CalibrationSetup::default() });
        let mut status = PrinterStatus::default();
        status.calibration.pending = vec![pending("endstop_phase stepper_z", &[("trigger_phase", "7/64")])];
        let helpers = catalog(&setup, &status);
        assert_eq!(helpers[0].id, HelperId::EndstopPhase);
        assert_eq!(
            steps_of(&helpers[0]),
            [StepId::Home, StepId::PhaseReport, StepId::PhaseCalibrate, StepId::SaveConfig]
        );
        assert!(helpers[0].pending);
    }

    fn tunable(object: &str) -> Heater {
        let pid = PidValues { kp: 1.0, ki: 1.0, kd: 1.0 };
        Heater { object: object.into(), pid: Some(pid), ..Heater::default() }
    }

    fn printing(state: PrintState) -> PrinterStatus {
        let mut status = PrinterStatus { klippy_state: KlippyState::Ready, ..PrinterStatus::default() };
        status.job.state = state;
        status
    }

    #[test]
    fn only_configured_helpers_appear() {
        let setup = setup_with(CalibrationSetup { bed_mesh: true, ..CalibrationSetup::default() });
        let helpers = catalog(&setup, &PrinterStatus::default());
        assert_eq!(helpers.len(), 1);
        assert_eq!(helpers[0].id, HelperId::BedMesh);
        assert_eq!(
            steps_of(&helpers[0]),
            [StepId::Home, StepId::MeasureMesh, StepId::MeshProfiles, StepId::SaveConfig]
        );
    }

    #[test]
    fn leveling_lists_only_the_steps_the_printer_has() {
        let setup = Setup {
            leveling: Some(Leveling::QuadGantry),
            calibration: CalibrationSetup { screws_tilt: true, ..CalibrationSetup::default() },
            ..Setup::default()
        };
        let helpers = catalog(&setup, &PrinterStatus::default());
        assert_eq!(steps_of(&helpers[0]), [StepId::Home, StepId::Level, StepId::MeasureScrews]);
    }

    #[test]
    fn heaters_come_first_and_carry_their_targets() {
        let setup = setup_with(CalibrationSetup { bed_mesh: true, ..CalibrationSetup::default() });
        let status =
            PrinterStatus { heaters: vec![tunable("extruder"), tunable("heater_bed")], ..PrinterStatus::default() };
        let helpers = catalog(&setup, &status);
        assert_eq!(helpers[0].id, HelperId::Heaters);
        assert_eq!(helpers[0].group, Group::Hardware);
        assert_eq!(helpers[0].targets, ["extruder", "heater_bed"]);
        assert_eq!(helpers[1].id, HelperId::BedMesh);
    }

    #[test]
    fn a_paused_print_locks_moving_steps_but_not_the_views() {
        let setup = setup_with(CalibrationSetup { bed_mesh: true, ..CalibrationSetup::default() });
        let mut status = printing(PrintState::Paused);
        status.heaters = vec![tunable("extruder")];
        let helpers = catalog(&setup, &status);
        let availability =
            |helper: &Helper, id| helper.steps.iter().find(|step| step.id == id).unwrap().availability.clone();
        let mesh = helpers.iter().find(|helper| helper.id == HelperId::BedMesh).unwrap();
        let heaters = &helpers[0];
        assert_eq!(availability(mesh, StepId::Home), Availability::Locked(CommandError::PrintNeedsPosition));
        assert_eq!(availability(mesh, StepId::MeasureMesh), Availability::Locked(CommandError::PrintNeedsPosition));
        assert_eq!(availability(mesh, StepId::MeshProfiles), Availability::Ready);
        assert_eq!(availability(heaters, StepId::Tune), Availability::Locked(CommandError::PrintRunning));
    }

    #[test]
    fn pending_marks_the_helper_it_belongs_to() {
        let setup = Setup {
            probe: true,
            calibration: CalibrationSetup { bed_mesh: true, ..Default::default() },
            ..Setup::default()
        };
        let mut status = PrinterStatus::default();
        status.calibration.pending = vec![PendingSection { section: "probe".into(), options: Some(Vec::new()) }];
        let helpers = catalog(&setup, &status);
        let pending: Vec<HelperId> = helpers.iter().filter(|helper| helper.pending).map(|helper| helper.id).collect();
        assert_eq!(pending, [HelperId::ZHeight]);
    }

    #[test]
    fn a_step_whose_command_is_a_macro_says_so() {
        let mut setup = setup_with(CalibrationSetup { bed_mesh: true, ..CalibrationSetup::default() });
        setup.renamed_builtins.insert("BED_MESH_CALIBRATE".into());
        let helpers = catalog(&setup, &PrinterStatus::default());
        let hint = |id| helpers[0].steps.iter().find(|step| step.id == id).unwrap().macro_hint.clone();
        assert_eq!(hint(StepId::MeasureMesh).as_deref(), Some("BED_MESH_CALIBRATE"));
        assert_eq!(hint(StepId::Home), None);
    }

    #[test]
    fn z_height_has_the_first_layer_and_applying_and_a_paper_test_where_klipper_offers_one() {
        let later = [StepId::FirstLayer, StepId::ApplyOffset];
        let probe = Setup { probe: true, ..Setup::default() };
        let helpers = catalog(&probe, &PrinterStatus::default());
        let z_height = helper_of(&helpers, HelperId::ZHeight);
        assert_eq!(steps_of(z_height), [&[StepId::Home, StepId::PaperTest][..], &later].concat());
        assert_eq!(z_height.steps[1].builtin, "PROBE_CALIBRATE");
        assert_eq!(z_height.steps[3].builtin, "Z_OFFSET_APPLY_PROBE");

        let mut eddy_and_endstop = Setup { probe: true, eddy_probe: Some("eddy".into()), ..Setup::default() };
        eddy_and_endstop.calibration.z_endstop = true;
        let helpers = catalog(&eddy_and_endstop, &PrinterStatus::default());
        let z_height = helper_of(&helpers, HelperId::ZHeight);
        assert_eq!(z_height.steps[1].builtin, "Z_ENDSTOP_CALIBRATE");
        assert_eq!(z_height.steps[3].builtin, "Z_OFFSET_APPLY_ENDSTOP");

        let mut probe_and_endstop = Setup { probe: true, ..Setup::default() };
        probe_and_endstop.calibration.z_endstop = true;
        let helpers = catalog(&probe_and_endstop, &PrinterStatus::default());
        let z_height = helper_of(&helpers, HelperId::ZHeight);
        assert_eq!(
            steps_of(z_height),
            [&[StepId::Home, StepId::PaperTest, StepId::ProbePaperTest][..], &later].concat()
        );
        assert_eq!(z_height.steps[1].builtin, "Z_ENDSTOP_CALIBRATE");
        assert_eq!(z_height.steps[2].builtin, "PROBE_CALIBRATE");
        assert_eq!(z_height.steps[4].builtin, "Z_OFFSET_APPLY_ENDSTOP");
    }

    #[test]
    fn an_eddy_probe_measures_its_z_heights_itself_and_applying_stays_open_in_a_print() {
        let setup = Setup { probe: true, eddy_probe: Some("eddy".into()), ..Setup::default() };
        let helpers = catalog(&setup, &printing(PrintState::Printing));
        let ids: Vec<HelperId> = helpers.iter().map(|helper| helper.id).collect();
        assert_eq!(ids, [HelperId::EddyProbe, HelperId::Probe, HelperId::ZHeight]);
        assert_eq!(steps_of(&helpers[1]), [StepId::Home, StepId::ProbeAccuracy], "no mark for an Eddy probe");
        let z_height = &helpers[2];
        assert_eq!(steps_of(z_height), [StepId::FirstLayer, StepId::ApplyOffset]);
        assert!(z_height.steps.iter().all(|step| step.availability == Availability::Ready));
        assert_eq!(
            helpers[0].steps[0].availability,
            Availability::Locked(CommandError::PrintMovesMachine),
            "drive current"
        );
    }

    #[test]
    fn only_a_babystep_can_be_applied_and_tap_needs_its_threshold() {
        let mut status = PrinterStatus::default();
        assert!(!can_apply_z_offset(&status));
        status.motion.homing_origin[2] = -0.05;
        assert!(can_apply_z_offset(&status));
        let mut setup = Setup { probe: true, eddy_probe: Some("eddy".into()), ..Setup::default() };
        assert!(!offers_tap_offset(&setup, &status));
        let mut eddy = EddyProbe { name: "eddy".into(), ..EddyProbe::default() };
        eddy.tap_threshold.current = Some("0.582".into());
        status.calibration.eddy = Some(eddy);
        assert!(offers_tap_offset(&setup, &status));
        setup.calibration.z_endstop = true;
        assert!(!offers_tap_offset(&setup, &status), "the Z endstop sets the zero");
    }

    #[test]
    fn an_applied_tap_offset_is_pending_for_z_height() {
        let setup = Setup { probe: true, eddy_probe: Some("eddy".into()), ..Setup::default() };
        let mut status = PrinterStatus::default();
        status.calibration.eddy = Some(EddyProbe { name: "eddy".into(), ..EddyProbe::default() });
        let options = Some(vec![("tap_z_offset".to_owned(), "0.050".to_owned())]);
        status.calibration.pending = vec![PendingSection { section: "probe_eddy_current eddy".into(), options }];
        let pending: Vec<HelperId> =
            catalog(&setup, &status).iter().filter(|helper| helper.pending).map(|helper| helper.id).collect();
        assert_eq!(pending, [HelperId::ZHeight], "no calibration of the Eddy probe itself");
    }

    #[test]
    fn a_bltouch_offset_belongs_to_z_height() {
        let setup = Setup { probe: true, ..Setup::default() };
        let mut status = PrinterStatus::default();
        status.calibration.pending = vec![PendingSection { section: "bltouch".into(), options: Some(Vec::new()) }];
        assert!(helper_of(&catalog(&setup, &status), HelperId::ZHeight).pending);
    }

    #[test]
    fn refusal_during_print_matches_what_dispatch_refused() {
        let running = printing(PrintState::Printing);
        let paused = printing(PrintState::Paused);
        let jog = Command::Jog { axis: crate::sources::klipper::Axis::X, distance: 1.0 };
        assert_eq!(jog.refusal_during_print(&running), Some(CommandError::PrintMovesMachine));
        let home = Command::Home { x: true, y: true, z: true };
        assert_eq!(home.refusal_during_print(&paused), Some(CommandError::PrintNeedsPosition));
        assert_eq!(Command::SaveConfig.refusal_during_print(&running), Some(CommandError::PrintRunning));
        let load = Command::LoadBedMesh { profile: "default".into() };
        assert_eq!(load.refusal_during_print(&paused), Some(CommandError::PrintNeedsPosition));
        assert_eq!(Command::SaveBedMesh { profile: "default".into() }.refusal_during_print(&paused), None);
    }
}
