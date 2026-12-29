//! Which step the values waiting for `SAVE_CONFIG` belong to: the one mapping of Klipper's pending sections to helper,
//! step and target. The catalog marks helpers by it, the result watcher notices new results, and the app shows it.

use super::catalog::{HelperId, StepId};
use super::results::{ResultKey, SetupResults, StepResult};
use crate::domain::pid_tuning::pending_values;
use crate::sources::PrinterStatus;
use crate::sources::klipper::{DRIFT_PREFIX, PendingSection, Setup, table_span};

/// Where the paper test writes its offset: `PROBE_CALIBRATE` under the probe's own section name (klippy `probe.py`
/// `probe_calibrate_finalize`, `config.get_name()`), `Z_ENDSTOP_CALIBRATE` under the Z stepper.
const Z_OFFSET_SECTIONS: [&str; 5] = ["probe", "bltouch", "smart_effector", "load_cell_probe", Z_STEPPER_SECTION];
const Z_STEPPER_SECTION: &str = "stepper_z";
/// The section `AXIS_TWIST_COMPENSATION_CALIBRATE` leaves its values in (`axis_twist_compensation.py` l.330-348).
const AXIS_TWIST_SECTION: &str = "axis_twist_compensation";
/// The section `SHAPER_CALIBRATE` leaves `shaper_type_<axis>` and `shaper_freq_<axis>` in (`shaper_calibrate.py`
/// l.418-425).
pub const INPUT_SHAPER_SECTION: &str = "input_shaper";
/// The options a load cell's calibration leaves in its section (`load_cell.py` l.435-447).
const LOAD_CELL_OPTIONS: [&str; 2] = ["counts_per_gram", "reference_tare_counts"];
/// The section `BED_TILT_CALIBRATE` leaves `x_adjust`, `y_adjust` and `z_adjust` in (`bed_tilt.py` l.41-44).
const BED_TILT_SECTION: &str = "bed_tilt";
/// `DELTA_CALIBRATE` leaves `delta_radius` in `[printer]` and `angle`, `arm_length`, `position_endstop` in each tower's
/// stepper (`kinematics/delta.py` l.220-228), and its probed heights in `[delta_calibrate]`
/// (`delta_calibrate.py` l.132-154).
const DELTA_SECTION: &str = "delta_calibrate";
const PRINTER_SECTION: &str = "printer";
pub const DELTA_RADIUS: &str = "delta_radius";
const DELTA_STEPPERS: [&str; 3] = ["stepper_a", "stepper_b", "stepper_c"];
/// `ENDSTOP_PHASE_CALIBRATE STEPPER=` replaces `[endstop_phase <stepper>]` with its `trigger_phase`
/// (`endstop_phase.py` l.183-187).
const ENDSTOP_PHASE_PREFIX: &str = "endstop_phase ";
const TRIGGER_PHASE: &str = "trigger_phase";
/// A measurement saves its mesh for `SAVE_CONFIG` in `[bed_mesh <profile>]` (klippy `bed_mesh.py` `probe_finalize`,
/// `save_profile`); loading a profile saves nothing.
const MESH_PREFIX: &str = "bed_mesh ";
const MESH_PROFILE: &str = "profile";
/// Highest minus lowest point of the mesh in mm.
const MESH_RANGE: &str = "range";
const MESH_RANGE_DECIMALS: usize = 3;
/// The options `PID_CALIBRATE` sets, spelled as Klipper reports them (`pid_calibrate.py` l.51-56).
const PID_OPTIONS: [&str; 3] = ["pid_Kp", "pid_Ki", "pid_Kd"];
/// The option of an Eddy probe that `Z_OFFSET_APPLY_PROBE METHOD=tap` sets (`probe_eddy_current.py` l.314).
pub const TAP_Z_OFFSET: &str = "tap_z_offset";
/// The option of the Eddy probe's table (`probe_eddy_current.py` `_save_calibration`).
const EDDY_TABLE: &str = "calibrate";
/// The Eddy options of the other steps (`ldc1612.py` l.68-73, `probe_eddy_current.py` l.433-437).
pub const DRIVE_CURRENT: &str = "reg_drive_current";
pub const TAP_THRESHOLD: &str = "tap_threshold";
/// The value of an applied babystep that shifted the Eddy probe's table: the babystep, as no single option shows it.
const TABLE_SHIFT: &str = "babystep";
/// What a Z heights result keeps of the table.
const TABLE_POINTS: &str = "points";
pub const TABLE_RANGE: &str = "range";
const TABLE_DECIMALS: usize = 3;
/// The lowest temperature a drift calibration covers (`temperature_probe.py` l.649-650).
pub const DRIFT_MIN_TEMP: &str = "drift_calibration_min_temp";

type Options = Vec<(String, String)>;

/// What waits for `SAVE_CONFIG` for one step.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingStep {
    pub key: ResultKey,
    pub section: String,
    /// What the step shows and a result keeps, a large table only as its count and span; empty where Klipper's
    /// options say nothing a person reads (a removed mesh profile).
    pub values: Options,
    /// The step's options as Klipper holds them: only they tell a new table from one with the same span.
    options: Options,
}

impl PendingStep {
    fn new(helper: HelperId, step: StepId, section: &str, options: Options) -> Self {
        let key = ResultKey { helper, step, target: None };
        Self { key, section: section.to_owned(), values: options.clone(), options }
    }

    fn for_target(mut self, target: &str) -> Self {
        self.key.target = Some(target.to_owned());
        self
    }

    fn showing(self, values: Options) -> Self {
        Self { values, ..self }
    }

    /// Whether an option came or changed since `earlier`; options that vanished (`SAVE_CONFIG`) are nothing new.
    pub(super) fn is_new_since(&self, earlier: &[Self]) -> bool {
        let before = earlier.iter().find(|step| step.key == self.key && step.section == self.section);
        self.options.iter().any(|option| !before.is_some_and(|before| before.options.contains(option)))
    }

    /// Whether the paper test and applying a babystep both write this option (`Z_OFFSET_APPLY_*`): it stands here once
    /// for each of them, and only Klipper's `manual_probe` tells which one it was.
    pub(super) fn is_shared_z_value(&self) -> bool {
        matches!(self.key.step, StepId::PaperTest | StepId::ApplyOffset)
            && Z_OFFSET_SECTIONS.contains(&self.section.as_str())
    }
}

/// Everything waiting for `SAVE_CONFIG` that a step of a helper found, whoever ran it.
pub fn pending_steps(setup: &Setup, status: &PrinterStatus) -> Vec<PendingStep> {
    let mut steps = Vec::new();
    for pending in &status.calibration.pending {
        let section = pending.section.as_str();
        match &pending.options {
            Some(options) => steps.extend(section_steps(setup, status, section, options)),
            None if section.starts_with(MESH_PREFIX) => {
                steps.push(PendingStep::new(HelperId::BedMesh, StepId::MeshProfiles, section, Vec::new()));
            }
            None => {}
        }
    }
    steps.extend(delta_step(status));
    steps.extend(phase_step(status));
    steps
}

/// The steps that found what waits in one section; those spread over several sections follow in [`pending_steps`].
fn section_steps(setup: &Setup, status: &PrinterStatus, section: &str, options: &Options) -> Vec<PendingStep> {
    let step = |helper, step, options| PendingStep::new(helper, step, section, options);
    // The load cell probe's section holds the paper test's `z_offset` beside the load cell's calibration.
    let (cell, others): (Options, Options) =
        options.iter().cloned().partition(|(option, _)| LOAD_CELL_OPTIONS.contains(&option.as_str()));
    let mut steps = Vec::new();
    if !cell.is_empty() && setup.load_cells.iter().any(|load_cell| load_cell == section) {
        steps.push(step(HelperId::LoadCell, StepId::Calibrate, cell.clone()).for_target(section));
    }
    if Z_OFFSET_SECTIONS.contains(&section) {
        if section != Z_STEPPER_SECTION && setup.probe_beside_endstop() {
            // The Z endstop sets the zero: only the probe's own paper test writes here.
            if cell.is_empty() || !others.is_empty() {
                steps.push(step(HelperId::ZHeight, StepId::ProbePaperTest, others));
            }
        } else if cell.is_empty() || !others.is_empty() {
            steps.push(step(HelperId::ZHeight, StepId::PaperTest, others.clone()));
            steps.push(step(HelperId::ZHeight, StepId::ApplyOffset, others));
        }
    } else if is_drift_section(setup, section) {
        let shown = others.iter().filter(|(option, _)| option == DRIFT_MIN_TEMP).cloned().collect();
        steps.push(step(HelperId::EddyProbe, StepId::Drift, others).showing(shown));
    } else if is_eddy_section(setup, section) {
        let table_shift = status.calibration.eddy.as_ref().and_then(|eddy| eddy.table_shift);
        steps.extend(eddy_steps(section, others, table_shift));
    } else if section == AXIS_TWIST_SECTION {
        steps.push(step(HelperId::BedMesh, StepId::AxisTwist, others));
    } else if let Some(profile) = section.strip_prefix(MESH_PREFIX) {
        let shown = mesh_values(status).filter(|(active, _)| *active == profile);
        let shown = shown.map_or_default(|(_, values)| values);
        steps.push(step(HelperId::BedMesh, StepId::MeasureMesh, others).showing(shown));
    } else if section == BED_TILT_SECTION {
        steps.push(step(HelperId::Leveling, StepId::BedTilt, others));
    } else if section == INPUT_SHAPER_SECTION {
        steps.push(step(HelperId::Resonances, StepId::Shaper, others));
    } else if pending_values(status, section).is_some() {
        steps.push(step(HelperId::Heaters, StepId::Tune, pid_options(&others)).for_target(section));
    }
    steps
}

/// Whether `section` is the one of the printer's Eddy probe; the name may differ in case (`configfile.settings` is
/// lower case, `save_config_pending_items` keeps it).
fn is_eddy_section(setup: &Setup, section: &str) -> bool {
    setup.eddy_probe.as_ref().is_some_and(|name| section.eq_ignore_ascii_case(&format!("probe_eddy_current {name}")))
}

/// Whether `section` is the drift calibration of the printer's Eddy probe (`temperature_probe <name>`).
fn is_drift_section(setup: &Setup, section: &str) -> bool {
    setup.eddy_probe.as_ref().is_some_and(|name| section.eq_ignore_ascii_case(&format!("{DRIFT_PREFIX}{name}")))
}

/// The Eddy probe's section: an applied babystep (shifted table, new `tap_z_offset`) belongs to Z height, the rest to
/// the Eddy probe's own calibration.
fn eddy_steps(section: &str, options: Options, table_shift: Option<f64>) -> Vec<PendingStep> {
    let (applied, own): (Options, Options) = options
        .into_iter()
        .partition(|(option, _)| option == TAP_Z_OFFSET || (option == EDDY_TABLE && table_shift.is_some()));
    let mut shown: Options =
        table_shift.map(|shift| (TABLE_SHIFT.to_owned(), format!("{shift:.TABLE_DECIMALS$}"))).into_iter().collect();
    shown.extend(applied.iter().filter(|(option, _)| option == TAP_Z_OFFSET).cloned());
    let mut steps = Vec::new();
    if !applied.is_empty() {
        steps.push(PendingStep::new(HelperId::ZHeight, StepId::ApplyOffset, section, applied).showing(shown));
    }
    for step in [StepId::DriveCurrent, StepId::ZHeights, StepId::TapThreshold] {
        let mine: Options = own.iter().filter(|(option, _)| eddy_step_of(option) == step).cloned().collect();
        if !mine.is_empty() {
            let shown = mine.iter().flat_map(|(option, value)| eddy_values(option, value)).collect();
            steps.push(PendingStep::new(HelperId::EddyProbe, step, section, mine).showing(shown));
        }
    }
    steps
}

/// The step of the Eddy probe that writes `option` (`ldc1612.py` l.68-73, `probe_eddy_current.py` l.132, l.433-437).
fn eddy_step_of(option: &str) -> StepId {
    match option {
        DRIVE_CURRENT => StepId::DriveCurrent,
        TAP_THRESHOLD => StepId::TapThreshold,
        _ => StepId::ZHeights,
    }
}

/// What a step shows of an option: the Z heights table only as its count and span, never the whole table.
fn eddy_values(option: &str, value: &str) -> Options {
    if option != EDDY_TABLE {
        return vec![(option.to_owned(), value.to_owned())];
    }
    table_span(value).map_or_else(Vec::new, |(points, lowest, highest)| {
        vec![
            (TABLE_POINTS.to_owned(), points.to_string()),
            (TABLE_RANGE.to_owned(), format!("{lowest:.TABLE_DECIMALS$}-{highest:.TABLE_DECIMALS$}")),
        ]
    })
}

/// The active mesh's profile and what a measurement shows of it.
pub(super) fn mesh_values(status: &PrinterStatus) -> Option<(&str, Options)> {
    let state = status.calibration.bed_mesh.as_ref()?;
    let range = state.mesh.as_ref()?.range()?;
    let values = vec![
        (MESH_PROFILE.to_owned(), state.active.clone()),
        (MESH_RANGE.to_owned(), format!("{range:.MESH_RANGE_DECIMALS$}")),
    ];
    Some((&state.active, values))
}

/// Kp, Ki and Kd in this order, with the names and values as Klipper reports them.
fn pid_options(options: &Options) -> Options {
    PID_OPTIONS
        .iter()
        .filter_map(|wanted| options.iter().find(|(name, _)| name.eq_ignore_ascii_case(wanted)).cloned())
        .collect()
}

/// `delta_radius` and each tower's values as `stepper_a.angle`; the towers wait beside `[printer]`
/// (`kinematics/delta.py` l.220-228).
fn delta_step(status: &PrinterStatus) -> Option<PendingStep> {
    let pending = &status.calibration.pending;
    let mut values: Options =
        options_of(pending, PRINTER_SECTION).filter(|(option, _)| option == DELTA_RADIUS).cloned().collect();
    if values.is_empty() && !pending.iter().any(|pending| pending.section == DELTA_SECTION) {
        return None;
    }
    for stepper in DELTA_STEPPERS {
        values
            .extend(options_of(pending, stepper).map(|(option, value)| (format!("{stepper}.{option}"), value.clone())));
    }
    Some(PendingStep::new(HelperId::Leveling, StepId::DeltaCalibrate, PRINTER_SECTION, values))
}

fn options_of<'a>(pending: &'a [PendingSection], section: &str) -> impl Iterator<Item = &'a (String, String)> {
    pending
        .iter()
        .find(|pending| pending.section == section)
        .and_then(|pending| pending.options.as_ref())
        .into_iter()
        .flatten()
}

/// Each stepper whose phase waits, with that phase: one step keeps any number of them, each in its own
/// `[endstop_phase <stepper>]`.
fn phase_step(status: &PrinterStatus) -> Option<PendingStep> {
    let mut sections = status
        .calibration
        .pending
        .iter()
        .filter(|pending| pending.section.starts_with(ENDSTOP_PHASE_PREFIX))
        .peekable();
    let first = sections.peek()?.section.as_str();
    let phases = sections
        .filter_map(|pending| {
            let stepper = pending.section.strip_prefix(ENDSTOP_PHASE_PREFIX)?;
            let (_, phase) = pending.options.iter().flatten().find(|(option, _)| option == TRIGGER_PHASE)?;
            Some((stepper.to_owned(), phase.clone()))
        })
        .collect();
    Some(PendingStep::new(HelperId::EndstopPhase, StepId::PhaseCalibrate, first, phases))
}

/// What waits for the step `key`, without what the other Z height step is known to have found: the paper test and
/// applying write the same option.
pub fn waiting_values(pending: &[PendingStep], results: &SetupResults, key: &ResultKey) -> Options {
    let values: Options =
        pending.iter().filter(|step| step.key == *key).flat_map(|step| step.values.iter().cloned()).collect();
    let sibling = z_value_sibling(key.step).and_then(|step| results.get(&ResultKey { step, ..key.clone() }));
    if sibling.is_some() && !is_unnoticed(&values, sibling) { Vec::new() } else { values }
}

/// The other step of Z height whose result lands in the same option.
fn z_value_sibling(step: StepId) -> Option<StepId> {
    match step {
        StepId::PaperTest => Some(StepId::ApplyOffset),
        StepId::ApplyOffset => Some(StepId::PaperTest),
        _ => None,
    }
}

/// Whether the values waiting now are others than the result kept (or there is none): they came while Sailhand did
/// not watch.
pub fn is_unnoticed(waiting: &[(String, String)], stored: Option<&StepResult>) -> bool {
    waiting.iter().any(|(name, value)| {
        !stored.and_then(|result| result.value(name)).is_some_and(|kept| kept.trim() == value.trim())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::klipper::{BedMesh, BedMeshState, EddyProbe, MeshPoint};

    fn options(pairs: &[(&str, &str)]) -> Options {
        pairs.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect()
    }

    fn with_pending(sections: &[(&str, &[(&str, &str)])]) -> PrinterStatus {
        let mut status = PrinterStatus::default();
        status.calibration.pending = sections
            .iter()
            .map(|(section, pairs)| PendingSection { section: (*section).into(), options: Some(options(pairs)) })
            .collect();
        status
    }

    fn found(setup: &Setup, status: &PrinterStatus) -> Vec<(HelperId, StepId, Options)> {
        pending_steps(setup, status).into_iter().map(|step| (step.key.helper, step.key.step, step.values)).collect()
    }

    #[test]
    fn a_load_cell_probes_section_is_split_between_load_cell_and_z_height() {
        let setup = Setup { load_cells: vec!["load_cell_probe".into()], ..Setup::default() };
        let cell = [("counts_per_gram", "73.0"), ("reference_tare_counts", "-598")];
        let calibrated = pending_steps(&setup, &with_pending(&[("load_cell_probe", &cell)]));
        assert_eq!(calibrated.len(), 1);
        assert_eq!(calibrated[0].key.target.as_deref(), Some("load_cell_probe"));
        assert_eq!(calibrated[0].values, options(&cell));

        let both = with_pending(&[("load_cell_probe", &[cell[0], ("z_offset", "-0.1")])]);
        let offset = options(&[("z_offset", "-0.1")]);
        assert_eq!(
            found(&setup, &both),
            [
                (HelperId::LoadCell, StepId::Calibrate, options(&cell[..1])),
                (HelperId::ZHeight, StepId::PaperTest, offset.clone()),
                (HelperId::ZHeight, StepId::ApplyOffset, offset),
            ]
        );
    }

    #[test]
    fn an_applied_babystep_in_the_eddy_section_belongs_to_z_height_alone() {
        let setup = Setup { eddy_probe: Some("btt".into()), ..Setup::default() };
        let mut status =
            with_pending(&[("probe_eddy_current BTT", &[("calibrate", "0.5:1"), ("tap_z_offset", "0.05")])]);
        status.calibration.eddy = Some(EddyProbe { table_shift: Some(-0.05), ..EddyProbe::default() });
        let applied = options(&[("babystep", "-0.050"), ("tap_z_offset", "0.05")]);
        assert_eq!(found(&setup, &status), [(HelperId::ZHeight, StepId::ApplyOffset, applied)]);

        status.calibration.eddy = None;
        assert_eq!(
            found(&setup, &status),
            [
                (HelperId::ZHeight, StepId::ApplyOffset, options(&[("tap_z_offset", "0.05")])),
                (HelperId::EddyProbe, StepId::ZHeights, options(&[("points", "1"), ("range", "0.500-0.500")])),
            ],
            "a table that is no shift is a measurement"
        );
    }

    #[test]
    fn a_waiting_mesh_shows_its_span_while_it_is_active_and_never_its_points() {
        let mut status = with_pending(&[("bed_mesh default", &[("points", "0.1, 0.2")])]);
        assert_eq!(found(&Setup::default(), &status), [(HelperId::BedMesh, StepId::MeasureMesh, Vec::new())]);
        let rows = vec![vec![MeshPoint::Measured(0.1), MeshPoint::Measured(0.2)]];
        let mesh = BedMesh { min: [0.0; 2], max: [1.0; 2], rows, faulty: Vec::new() };
        status.calibration.bed_mesh =
            Some(BedMeshState { active: "default".into(), profiles: vec![], mesh: Some(mesh) });
        let span = options(&[("profile", "default"), ("range", "0.100")]);
        assert_eq!(found(&Setup::default(), &status), [(HelperId::BedMesh, StepId::MeasureMesh, span)]);
    }

    #[test]
    fn a_removed_mesh_profile_waits_without_values() {
        let mut status = PrinterStatus::default();
        status.calibration.pending = vec![PendingSection { section: "bed_mesh old".into(), options: None }];
        assert_eq!(found(&Setup::default(), &status), [(HelperId::BedMesh, StepId::MeshProfiles, Vec::new())]);
    }

    #[test]
    fn options_no_step_writes_belong_to_none() {
        let status = with_pending(&[
            ("printer", &[("max_accel", "3000")]),
            ("stepper_x", &[("position_endstop", "1")]),
            ("extruder", &[("pressure_advance", "0.04")]),
        ]);
        assert_eq!(found(&Setup::default(), &status), []);
    }

    #[test]
    fn a_new_table_with_the_same_span_is_new() {
        let setup = Setup { eddy_probe: Some("btt".into()), ..Setup::default() };
        let table =
            |points| pending_steps(&setup, &with_pending(&[("probe_eddy_current btt", &[("calibrate", points)])]));
        let (before, after) = (table("0.5:3300.1,4.0:3000.3"), table("0.5:3300.2,4.0:3000.3"));
        assert_eq!(before[0].values, after[0].values);
        assert!(after[0].is_new_since(&before));
        assert!(!after[0].is_new_since(&after));
    }
}
