//! What each helper offers on this printer: its steps in order, whether a print locks a step, and the macro that
//! stands in for a Klipper command.

use super::super::pid_tuning::tunable_heaters;
use crate::commands::{Command, CommandError, SetupEffect};
use crate::sources::PrinterStatus;
use crate::sources::klipper::DRIFT_PREFIX;
use crate::sources::klipper::Leveling;
use crate::sources::klipper::Setup;
use crate::sources::klipper::ZReference;
use crate::sources::klipper::commands as klipper;

/// Where the paper test writes its offset: `PROBE_CALIBRATE` under the probe's own section name (klippy `probe.py`
/// `probe_calibrate_finalize`, `config.get_name()`), `Z_ENDSTOP_CALIBRATE` under the Z stepper.
pub const Z_OFFSET_SECTIONS: [&str; 5] = ["probe", "bltouch", "smart_effector", "load_cell_probe", "stepper_z"];

/// Whether `section` is the one of the printer's Eddy probe; the name may differ in case (`configfile.settings` is
/// lower case, `save_config_pending_items` keeps it).
pub fn is_eddy_section(setup: &Setup, section: &str) -> bool {
    setup.eddy_probe.as_ref().is_some_and(|name| section.eq_ignore_ascii_case(&format!("probe_eddy_current {name}")))
}

/// Whether `section` is the drift calibration of the printer's Eddy probe (`temperature_probe <name>`).
pub fn is_drift_section(setup: &Setup, section: &str) -> bool {
    setup.eddy_probe.as_ref().is_some_and(|name| section.eq_ignore_ascii_case(&format!("{DRIFT_PREFIX}{name}")))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum HelperId {
    Heaters,
    ZHeight,
    EddyProbe,
    Leveling,
    BedMesh,
    Extruder,
    Resonances,
}

impl HelperId {
    pub fn key(self) -> &'static str {
        match self {
            Self::ZHeight => "z_height",
            Self::EddyProbe => "eddy_probe",
            Self::Leveling => "leveling",
            Self::BedMesh => "bed_mesh",
            Self::Heaters => "heaters",
            Self::Extruder => "extruder",
            Self::Resonances => "resonances",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        [Self::ZHeight, Self::EddyProbe, Self::Leveling, Self::BedMesh, Self::Heaters, Self::Extruder, Self::Resonances]
            .into_iter()
            .find(|helper| helper.key() == key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum StepId {
    Home,
    PaperTest,
    FirstLayer,
    ApplyOffset,
    DriveCurrent,
    FirstSetup,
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
}

impl StepId {
    pub fn key(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::PaperTest => "paper_test",
            Self::FirstLayer => "first_layer",
            Self::ApplyOffset => "apply_offset",
            Self::DriveCurrent => "drive_current",
            Self::FirstSetup => "first_setup",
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
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        [
            Self::Home,
            Self::PaperTest,
            Self::FirstLayer,
            Self::ApplyOffset,
            Self::DriveCurrent,
            Self::FirstSetup,
            Self::ZHeights,
            Self::TapThreshold,
            Self::Drift,
            Self::Level,
            Self::MeasureScrews,
            Self::AxisTwist,
            Self::AdjustScrews,
            Self::MeasureMesh,
            Self::MeshProfiles,
            Self::Tune,
            Self::Heat,
            Self::Extrude,
            Self::RotationDistance,
            Self::Accelerometer,
            Self::Shaper,
            Self::SaveConfig,
        ]
        .into_iter()
        .find(|step| step.key() == key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Basics,
    ZAndBed,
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

/// The helpers this printer has, Basics first, with the steps it can run now or after the print.
pub fn catalog(setup: &Setup, status: &PrinterStatus) -> Vec<Helper> {
    let targets = tunable_heaters(status);
    let mut helpers = Vec::new();
    let mut add = |id, group, targets: Vec<String>, steps: Vec<(StepId, StepKind)>| {
        let steps = steps.into_iter().map(|(step, kind)| build_step(step, kind, setup, status, &targets)).collect();
        let pending = has_pending(id, setup, status, &targets);
        helpers.push(Helper { id, group, targets, steps, pending });
    };
    use StepId::*;
    use StepKind::*;
    if !targets.is_empty() {
        add(HelperId::Heaters, Group::Basics, targets.clone(), vec![(Tune, Run), (SaveConfig, Save)]);
    }
    // Only Klipper's extruders; the gear of an MMU is its own (Block B).
    let extruders: Vec<String> = setup.extruders.iter().map(|extruder| extruder.name.clone()).collect();
    if !extruders.is_empty() {
        add(
            HelperId::Extruder,
            Group::Basics,
            extruders,
            vec![(Heat, Command), (Extrude, Command), (RotationDistance, Command)],
        );
    }
    if setup.resonance.is_some() {
        // Klipper's order: query, noise, then calibrate (`docs/Measuring_Resonances.md` l.406-445).
        let steps = vec![(Home, Command), (Accelerometer, Command), (Shaper, Run), (SaveConfig, Save)];
        add(HelperId::Resonances, Group::Basics, Vec::new(), steps);
    }
    if let Some(reference) = setup.z_reference() {
        // An Eddy probe registers no `PROBE_CALIBRATE`; its paper test is part of the Eddy probe helper.
        let mut steps =
            if reference == ZReference::Eddy { Vec::new() } else { vec![(Home, Command), (PaperTest, Mode)] };
        steps.extend([(FirstLayer, Live), (ApplyOffset, Command), (SaveConfig, Save)]);
        add(HelperId::ZHeight, Group::ZAndBed, Vec::new(), steps);
    }
    if setup.eddy_probe.is_some() {
        add(HelperId::EddyProbe, Group::ZAndBed, Vec::new(), eddy_steps(setup, status));
    }
    if setup.leveling.is_some() || setup.calibration.screws_tilt || setup.calibration.bed_screws {
        let mut steps = vec![(Home, Command)];
        if setup.leveling.is_some() {
            steps.push((Level, Command));
        }
        if setup.calibration.screws_tilt {
            steps.push((MeasureScrews, Command));
        }
        if setup.calibration.bed_screws {
            steps.push((AdjustScrews, Mode));
        }
        add(HelperId::Leveling, Group::ZAndBed, Vec::new(), steps);
    }
    if setup.calibration.bed_mesh {
        // Klipper's order: the twist before the mesh (`docs/Axis_Twist_Compensation.md` l.24-54).
        let mut steps = vec![(Home, Command)];
        if !setup.calibration.axis_twist.is_empty() {
            steps.push((AxisTwist, Mode));
        }
        steps.extend([(MeasureMesh, Command), (MeshProfiles, View), (SaveConfig, Save)]);
        add(HelperId::BedMesh, Group::ZAndBed, Vec::new(), steps);
    }
    helpers
}

/// The order of Klipper's guide: drive current, Z heights (first without homing, if Z homes by the probe), tap, drift
/// (`docs/Eddy_Probe.md`, as reordered in Klipper3d/klipper#7451). Tap and drift only where Klipper has the commands.
fn eddy_steps(setup: &Setup, status: &PrinterStatus) -> Vec<(StepId, StepKind)> {
    let mut steps = vec![(StepId::DriveCurrent, StepKind::Command)];
    if needs_first_setup(setup, status) {
        steps.push((StepId::FirstSetup, StepKind::Command));
    }
    steps.push((StepId::ZHeights, StepKind::Mode));
    if setup.knows_command(klipper::EDDY_TAP_CALIBRATE) {
        steps.push((StepId::TapThreshold, StepKind::Command));
    }
    if setup.eddy_drift && setup.knows_command(klipper::DRIFT_CALIBRATE) {
        steps.push((StepId::Drift, StepKind::Run));
    }
    steps.push((StepId::SaveConfig, StepKind::Save));
    steps
}

/// Z homes by the Eddy probe, which has no Z heights yet: Z cannot home before they are measured
/// (`docs/Eddy_Probe.md` l.361-412).
pub fn needs_first_setup(setup: &Setup, status: &PrinterStatus) -> bool {
    setup.z_homes_by_probe
        && status
            .calibration
            .eddy
            .as_ref()
            .is_some_and(|eddy| eddy.calibration_points.current.is_none() && eddy.calibration_points.pending.is_none())
}

fn build_step(id: StepId, kind: StepKind, setup: &Setup, status: &PrinterStatus, targets: &[String]) -> Step {
    let builtin = builtin_of(id, setup);
    let availability = match command_of(id, targets) {
        Some(command) => command.refusal_during_print(status).map_or(Availability::Ready, Availability::Locked),
        None => Availability::Ready,
    };
    let macro_hint = (!builtin.is_empty() && setup.renamed_builtins.contains(builtin)).then(|| builtin.to_owned());
    Step { id, kind, availability, builtin, macro_hint }
}

/// The command the step sends first, to ask what a print allows; `None` for a step that only looks.
fn command_of(step: StepId, targets: &[String]) -> Option<Command> {
    Some(match step {
        StepId::Home => Command::Home { x: true, y: true, z: true },
        StepId::PaperTest => Command::CalibrateZ,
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
        StepId::Extrude | StepId::RotationDistance => {
            Command::SetupScript { script: String::new(), effect: SetupEffect::Extrudes }
        }
        StepId::Accelerometer => Command::SetupScript { script: String::new(), effect: SetupEffect::Quiet },
        StepId::Shaper => Command::SetupScript { script: String::new(), effect: SetupEffect::Moves },
        StepId::DriveCurrent => Command::CalibrateEddyDriveCurrent,
        StepId::FirstSetup | StepId::ZHeights | StepId::TapThreshold | StepId::Drift => {
            Command::SetupScript { script: String::new(), effect: SetupEffect::Moves }
        }
        // Only opens the list; what it sends is locked there. The babystep is Tune's, open in a print.
        StepId::MeshProfiles | StepId::FirstLayer => return None,
    })
}

fn builtin_of(step: StepId, setup: &Setup) -> &'static str {
    match step {
        StepId::Home => klipper::HOME,
        StepId::PaperTest if setup.z_reference() == Some(ZReference::Probe) => klipper::PROBE_CALIBRATE,
        StepId::PaperTest => klipper::Z_ENDSTOP_CALIBRATE,
        StepId::FirstLayer => klipper::SET_GCODE_OFFSET,
        StepId::ApplyOffset if setup.z_reference() == Some(ZReference::Endstop) => klipper::APPLY_Z_OFFSET_TO_ENDSTOP,
        StepId::ApplyOffset => klipper::APPLY_Z_OFFSET_TO_PROBE,
        StepId::DriveCurrent => klipper::EDDY_DRIVE_CURRENT,
        StepId::ZHeights => klipper::EDDY_CALIBRATE,
        StepId::TapThreshold => klipper::EDDY_TAP_CALIBRATE,
        StepId::Drift => klipper::DRIFT_CALIBRATE,
        StepId::FirstSetup => "",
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

/// Whether an applied babystep waits in the Eddy probe's section: a shifted table or a new `tap_z_offset`.
pub fn eddy_offset_pending(status: &PrinterStatus) -> bool {
    status.calibration.eddy.as_ref().is_some_and(|eddy| {
        let section = eddy.section();
        eddy.table_shift.is_some()
            || status.calibration.pending.iter().any(|pending| {
                pending.section.eq_ignore_ascii_case(&section)
                    && pending.options.iter().flatten().any(|(option, _)| option == TAP_Z_OFFSET)
            })
    })
}

/// The section `AXIS_TWIST_COMPENSATION_CALIBRATE` leaves its values in (`axis_twist_compensation.py` l.330-348).
pub const AXIS_TWIST_SECTION: &str = "axis_twist_compensation";

/// The section `SHAPER_CALIBRATE` leaves `shaper_type_<axis>` and `shaper_freq_<axis>` in (`shaper_calibrate.py`
/// l.418-425).
pub const INPUT_SHAPER_SECTION: &str = "input_shaper";

/// The option of an Eddy probe that `Z_OFFSET_APPLY_PROBE METHOD=tap` sets (`probe_eddy_current.py` l.314).
pub const TAP_Z_OFFSET: &str = "tap_z_offset";

/// Whether a section `SAVE_CONFIG` would write belongs to the helper.
fn has_pending(helper: HelperId, setup: &Setup, status: &PrinterStatus, targets: &[String]) -> bool {
    if helper == HelperId::ZHeight && eddy_offset_pending(status) {
        return true;
    }
    status.calibration.pending.iter().any(|pending| {
        let section = pending.section.as_str();
        match helper {
            HelperId::ZHeight => Z_OFFSET_SECTIONS.contains(&section),
            HelperId::EddyProbe => is_eddy_section(setup, section) || is_drift_section(setup, section),
            HelperId::BedMesh => section.starts_with("bed_mesh ") || section == AXIS_TWIST_SECTION,
            HelperId::Heaters => targets.iter().any(|target| target == section),
            HelperId::Resonances => section == INPUT_SHAPER_SECTION,
            HelperId::Leveling | HelperId::Extruder => false,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::klipper::{
        CalibrationSetup, EddyProbe, Heater, KlippyState, PendingSection, PidValues, PrintState,
    };

    fn setup_with(calibration: CalibrationSetup) -> Setup {
        Setup { calibration, ..Setup::default() }
    }

    fn steps_of(helper: &Helper) -> Vec<StepId> {
        helper.steps.iter().map(|step| step.id).collect()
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
        assert_eq!(helpers[0].group, Group::Basics);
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
        let later = [StepId::FirstLayer, StepId::ApplyOffset, StepId::SaveConfig];
        let probe = Setup { probe: true, ..Setup::default() };
        let helpers = catalog(&probe, &PrinterStatus::default());
        assert_eq!(steps_of(&helpers[0]), [&[StepId::Home, StepId::PaperTest][..], &later].concat());
        assert_eq!(helpers[0].steps[1].builtin, "PROBE_CALIBRATE");
        assert_eq!(helpers[0].steps[3].builtin, "Z_OFFSET_APPLY_PROBE");

        let mut eddy_and_endstop = Setup { probe: true, eddy_probe: Some("eddy".into()), ..Setup::default() };
        eddy_and_endstop.calibration.z_endstop = true;
        let helpers = catalog(&eddy_and_endstop, &PrinterStatus::default());
        assert_eq!(helpers[0].id, HelperId::ZHeight);
        assert_eq!(helpers[0].steps[1].builtin, "Z_ENDSTOP_CALIBRATE");
        assert_eq!(helpers[0].steps[3].builtin, "Z_OFFSET_APPLY_ENDSTOP");
    }

    #[test]
    fn an_eddy_probe_measures_its_z_heights_itself_and_applying_stays_open_in_a_print() {
        let setup = Setup { probe: true, eddy_probe: Some("eddy".into()), ..Setup::default() };
        let helpers = catalog(&setup, &printing(PrintState::Printing));
        let ids: Vec<HelperId> = helpers.iter().map(|helper| helper.id).collect();
        assert_eq!(ids, [HelperId::ZHeight, HelperId::EddyProbe]);
        assert_eq!(steps_of(&helpers[0]), [StepId::FirstLayer, StepId::ApplyOffset, StepId::SaveConfig]);
        assert!(helpers[0].steps[..2].iter().all(|step| step.availability == Availability::Ready));
        assert_eq!(helpers[0].steps[2].availability, Availability::Locked(CommandError::PrintRunning));
        assert_eq!(
            helpers[1].steps[0].availability,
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
        let options = Some(vec![(TAP_Z_OFFSET.to_owned(), "0.050".to_owned())]);
        status.calibration.pending = vec![PendingSection { section: "probe_eddy_current eddy".into(), options }];
        assert!(catalog(&setup, &status).iter().all(|helper| helper.pending), "Z height and Eddy probe");
    }

    #[test]
    fn a_bltouch_offset_belongs_to_z_height_and_the_eddy_section_ignores_case() {
        let setup = Setup { probe: true, ..Setup::default() };
        let mut status = PrinterStatus::default();
        status.calibration.pending = vec![PendingSection { section: "bltouch".into(), options: Some(Vec::new()) }];
        assert!(catalog(&setup, &status)[0].pending);
        let eddy = Setup { eddy_probe: Some("btt".into()), ..Setup::default() };
        assert!(is_eddy_section(&eddy, "probe_eddy_current BTT"));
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
