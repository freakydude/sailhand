//! The last result of each setup step, noticed from changes in the printer status.

use super::catalog::{HelperId, StepId};
use super::pending::{PendingStep, mesh_values, pending_steps};
use crate::sources::PrinterStatus;
use crate::sources::klipper::{CalibrationMode, ScrewAdjustment, Setup};
use std::collections::BTreeMap;

/// Which step of which helper a result belongs to; `target` is the heater (or later extruder, tool) it was found for.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ResultKey {
    pub helper: HelperId,
    pub step: StepId,
    pub target: Option<String>,
}

/// What a step found: Unix seconds of the observation, the config section the values wait for, the named values.
#[derive(Clone, Debug, PartialEq)]
pub struct StepResult {
    pub at: i64,
    pub section: Option<String>,
    pub values: Vec<(String, String)>,
}

impl StepResult {
    /// The value named `name`, as the step found it.
    pub fn value(&self, name: &str) -> Option<&str> {
        self.values.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
    }

    /// The value named `name` as a number.
    pub fn number(&self, name: &str) -> Option<f64> {
        self.value(name)?.parse().ok()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SetupResults(pub BTreeMap<ResultKey, StepResult>);

impl SetupResults {
    pub fn get(&self, key: &ResultKey) -> Option<&StepResult> {
        self.0.get(key)
    }

    /// The newest result of any step (and target) of a helper.
    pub fn latest_of(&self, helper: HelperId) -> Option<&StepResult> {
        self.0.iter().filter(|(key, _)| key.helper == helper).map(|(_, result)| result).max_by_key(|result| result.at)
    }
}

/// Value of the screw the others are measured against; the key stays the screw's name, so no name gets lost.
const BASE_SCREW: &str = "base";
/// How Klipper reports the direction of a screw; stored in front of its turns.
const CLOCKWISE: &str = "CW";
const COUNTER_CLOCKWISE: &str = "CCW";
/// Name of a mesh Klipper does not save, an adaptive one (`bed_mesh.py` `ZMesh`).
const UNSAVED_MESH_PREFIX: &str = "adaptive-";
const LEVEL_APPLIED: &str = "applied";
const YES: &str = "yes";

/// Notices new results: the first status after `new` or `reset` is only the baseline. After that each observed
/// change to a value is a result; values that vanish (`SAVE_CONFIG`, a cleared mesh) are none.
#[derive(Default)]
pub struct ResultWatcher {
    baseline: Option<Observed>,
}

impl ResultWatcher {
    /// The results that differ from the previous status; `now` is the time they get, in Unix seconds.
    pub fn observe(&mut self, setup: &Setup, status: &PrinterStatus, now: i64) -> Vec<(ResultKey, StepResult)> {
        let current = Observed::of(setup, status);
        let results = match &self.baseline {
            Some(previous) => new_results(previous, &current, now),
            None => Vec::new(),
        };
        self.baseline = Some(current);
        results
    }

    /// Call when the printer changes or reconnects: its next status is only the baseline again.
    pub fn reset(&mut self) {
        self.baseline = None;
    }
}

/// The part of a status that results come from.
struct Observed {
    pending: Vec<PendingStep>,
    screws: Vec<ScrewAdjustment>,
    mesh: Option<MeshSummary>,
    leveling_applied: Option<bool>,
    /// Klipper waits in `manual_probe`: a Z value that appears now or right after comes from that paper test.
    manual_probe: bool,
}

#[derive(PartialEq)]
struct MeshSummary {
    profile: String,
    values: Vec<(String, String)>,
}

impl Observed {
    fn of(setup: &Setup, status: &PrinterStatus) -> Self {
        let calibration = &status.calibration;
        Self {
            pending: pending_steps(setup, status),
            screws: calibration.screws.clone(),
            mesh: mesh_values(status).map(|(profile, values)| MeshSummary { profile: profile.to_owned(), values }),
            leveling_applied: status.leveling_applied,
            manual_probe: matches!(calibration.mode, Some(CalibrationMode::ManualProbe { .. })),
        }
    }

    /// What waits for `SAVE_CONFIG` now and did not in `previous`.
    fn new_pending<'a>(&'a self, previous: &'a Self) -> impl Iterator<Item = &'a PendingStep> {
        self.pending.iter().filter(|step| step.is_new_since(&previous.pending))
    }
}

fn new_results(previous: &Observed, current: &Observed, now: i64) -> Vec<(ResultKey, StepResult)> {
    let mut results = pending_results(previous, current, now);
    results.extend(screws_result(previous, current, now));
    results.extend(mesh_result(previous, current, now));
    results.extend(level_result(previous, current, now));
    results
}

fn result(
    helper: HelperId,
    step: StepId,
    target: Option<String>,
    at: i64,
    section: Option<String>,
    values: Vec<(String, String)>,
) -> (ResultKey, StepResult) {
    (ResultKey { helper, step, target }, StepResult { at, section, values })
}

/// What newly waits for `SAVE_CONFIG`, as the result of the step that found it.
fn pending_results(previous: &Observed, current: &Observed, now: i64) -> Vec<(ResultKey, StepResult)> {
    let paper_test = previous.manual_probe || current.manual_probe;
    let z_step = if paper_test { StepId::PaperTest } else { StepId::ApplyOffset };
    current
        .new_pending(previous)
        .filter(|found| match found.key.step {
            // Noticed elsewhere: with the active mesh (`mesh_result`), and after the run with the `max_accel` that only
            // Klipper's answer holds (`resonance::shaper_result`).
            StepId::MeasureMesh | StepId::Shaper => false,
            step => !found.is_shared_z_value() || step == z_step,
        })
        .map(|found| {
            let section = Some(found.section.clone());
            (found.key.clone(), StepResult { at: now, section, values: found.values.clone() })
        })
        .collect()
}

fn screws_result(previous: &Observed, current: &Observed, now: i64) -> Option<(ResultKey, StepResult)> {
    if current.screws.is_empty() || current.screws == previous.screws {
        return None;
    }
    let values = current
        .screws
        .iter()
        .map(|screw| {
            let direction = if screw.clockwise { CLOCKWISE } else { COUNTER_CLOCKWISE };
            let value = if screw.is_base { BASE_SCREW.to_owned() } else { format!("{direction} {}", screw.turns) };
            (screw.name.clone(), value)
        })
        .collect();
    Some(result(HelperId::Leveling, StepId::MeasureScrews, None, now, None, values))
}

fn mesh_result(previous: &Observed, current: &Observed, now: i64) -> Option<(ResultKey, StepResult)> {
    let mesh = current.mesh.as_ref()?;
    // Only the waiting section of the active mesh has values.
    let probed =
        current.new_pending(previous).any(|found| found.key.step == StepId::MeasureMesh && !found.values.is_empty());
    let unsaved = mesh.profile.starts_with(UNSAVED_MESH_PREFIX) && previous.mesh.as_ref() != Some(mesh);
    (probed || unsaved).then(|| result(HelperId::BedMesh, StepId::MeasureMesh, None, now, None, mesh.values.clone()))
}

fn level_result(previous: &Observed, current: &Observed, now: i64) -> Option<(ResultKey, StepResult)> {
    let applied = previous.leveling_applied == Some(false) && current.leveling_applied == Some(true);
    applied.then(|| {
        let values = vec![(LEVEL_APPLIED.to_owned(), YES.to_owned())];
        result(HelperId::Leveling, StepId::Level, None, now, None, values)
    })
}

/// The screws of a stored measurement, to show them when Klipper has forgotten them (after a restart). Empty if a
/// line lacks its direction: a turn without it would send the screw the wrong way.
pub fn stored_screws(result: &StepResult) -> Vec<ScrewAdjustment> {
    let screws = result.values.iter().map(|(name, value)| {
        let is_base = value == BASE_SCREW;
        let (clockwise, turns) = match value.split_once(' ') {
            Some((CLOCKWISE, turns)) => (true, turns),
            Some((COUNTER_CLOCKWISE, turns)) => (false, turns),
            _ if is_base => (false, ""),
            _ => return None,
        };
        Some(ScrewAdjustment { name: name.clone(), z: 0.0, is_base, clockwise, turns: turns.to_owned() })
    });
    screws.collect::<Option<Vec<_>>>().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::klipper::{BedMesh, BedMeshState, CalibrationMode, MeshPoint, PendingSection};

    fn pending(section: &str, options: &[(&str, &str)]) -> PendingSection {
        let options = options.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
        PendingSection { section: section.into(), options: Some(options) }
    }

    fn with_pending(pending: Vec<PendingSection>) -> PrinterStatus {
        let mut status = PrinterStatus::default();
        status.calibration.pending = pending;
        status
    }

    fn values(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect()
    }

    fn key(helper: HelperId, step: StepId, target: Option<&str>) -> ResultKey {
        ResultKey { helper, step, target: target.map(str::to_owned) }
    }

    /// A watcher that has seen `first` as its baseline.
    fn watching(setup: &Setup, first: &PrinterStatus) -> ResultWatcher {
        let mut watcher = ResultWatcher::default();
        assert_eq!(watcher.observe(setup, first, 0), [], "the baseline is no result");
        watcher
    }

    fn screw(name: &str, is_base: bool, turns: &str) -> ScrewAdjustment {
        ScrewAdjustment { name: name.into(), z: 2.5, is_base, clockwise: true, turns: turns.into() }
    }

    fn with_mesh(profile: &str, lowest: f64, highest: f64) -> PrinterStatus {
        use MeshPoint::Measured;
        let mesh = BedMesh {
            min: [10.0, 10.0],
            max: [290.0, 290.0],
            rows: vec![vec![Measured(lowest), Measured(0.0)], vec![Measured(0.01), Measured(highest)]],
            faulty: Vec::new(),
        };
        let mut status = PrinterStatus::default();
        status.calibration.bed_mesh =
            Some(BedMeshState { active: profile.into(), profiles: vec![profile.into()], mesh: Some(mesh) });
        status
    }

    #[test]
    fn what_is_there_at_connect_is_not_a_new_result() {
        let mut watcher = ResultWatcher::default();
        let status = with_pending(vec![pending("probe", &[("z_offset", "0.550")])]);
        assert_eq!(watcher.observe(&Setup::default(), &status, 0), []);
        assert_eq!(watcher.observe(&Setup::default(), &status, 10), [], "still the same value");
    }

    /// Klipper waits in the paper test.
    fn paper_testing(mut status: PrinterStatus) -> PrinterStatus {
        status.calibration.mode = Some(CalibrationMode::ManualProbe { z: 0.6, lower: None, upper: None });
        status
    }

    #[test]
    fn a_new_pending_z_offset_is_a_paper_test_result() {
        let setup = Setup::default();
        let before = paper_testing(with_pending(vec![pending("probe", &[("z_offset", "0.550")])]));
        let mut watcher = watching(&setup, &before);
        let status = with_pending(vec![pending("probe", &[("z_offset", "0.600")])]);
        let expected = StepResult { at: 100, section: Some("probe".into()), values: values(&[("z_offset", "0.600")]) };
        assert_eq!(
            watcher.observe(&setup, &status, 100),
            [(key(HelperId::ZHeight, StepId::PaperTest, None), expected)]
        );
    }

    #[test]
    fn a_new_endstop_position_is_a_paper_test_result() {
        let setup = Setup::default();
        let mut watcher = watching(&setup, &paper_testing(PrinterStatus::default()));
        let status = with_pending(vec![pending("stepper_z", &[("position_endstop", "0.420")])]);
        let results = watcher.observe(&setup, &status, 5);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].0, key(HelperId::ZHeight, StepId::PaperTest, None));
        assert_eq!(results[0].1.section.as_deref(), Some("stepper_z"));
        assert_eq!(results[0].1.values, values(&[("position_endstop", "0.420")]));
    }

    #[test]
    fn a_new_z_value_outside_the_paper_test_is_an_applied_babystep() {
        let setup = Setup::default();
        let mut watcher = watching(&setup, &PrinterStatus::default());
        let status = with_pending(vec![pending("probe", &[("z_offset", "0.500")])]);
        let results = watcher.observe(&setup, &status, 5);
        assert_eq!(results[0].0, key(HelperId::ZHeight, StepId::ApplyOffset, None));
        assert_eq!(results[0].1.values, values(&[("z_offset", "0.500")]));
    }

    fn eddy_setup() -> Setup {
        Setup { probe: true, eddy_probe: Some("eddy".into()), ..Setup::default() }
    }

    fn with_eddy(options: &[(&str, &str)], table_shift: Option<f64>) -> PrinterStatus {
        let mut status = with_pending(vec![pending("probe_eddy_current eddy", options)]);
        let eddy = crate::sources::klipper::EddyProbe { name: "eddy".into(), table_shift, ..Default::default() };
        status.calibration.eddy = Some(eddy);
        status
    }

    #[test]
    fn a_shifted_eddy_table_or_tap_offset_is_applied_and_a_new_table_a_calibration() {
        let setup = eddy_setup();
        let mut watcher = watching(&setup, &PrinterStatus::default());
        let results = watcher.observe(&setup, &with_eddy(&[("calibrate", "shifted")], Some(-0.05)), 1);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].0, key(HelperId::ZHeight, StepId::ApplyOffset, None));
        assert_eq!(results[0].1.values, values(&[("babystep", "-0.050")]));

        let tap = with_eddy(&[("calibrate", "shifted"), ("tap_z_offset", "0.050")], Some(-0.05));
        let results = watcher.observe(&setup, &tap, 2);
        assert_eq!(results.len(), 1, "the tap offset is new, the shift stays in the result");
        assert_eq!(results[0].1.values, values(&[("babystep", "-0.050"), ("tap_z_offset", "0.050")]));

        let mut watcher = watching(&setup, &PrinterStatus::default());
        let table = "0.5:3300.1,1.0:3200.2,\n4.0:3000.3";
        let results = watcher.observe(&setup, &with_eddy(&[("calibrate", table)], None), 3);
        assert_eq!(results[0].0, key(HelperId::EddyProbe, StepId::ZHeights, None));
        assert_eq!(results[0].1.values, values(&[("points", "3"), ("range", "0.500-4.000")]), "never the whole table");
    }

    #[test]
    fn pid_values_are_kept_per_heater() {
        let setup = Setup::default();
        let mut watcher = watching(&setup, &PrinterStatus::default());
        let pid = |kp: &'static str| [("control", "pid"), ("pid_Kp", kp), ("pid_Ki", "1.152"), ("pid_Kd", "115.840")];
        let status =
            with_pending(vec![pending("extruder", &pid("23.104")), pending("heater_generic chamber", &pid("9.5"))]);

        let results = watcher.observe(&setup, &status, 7);

        let extruder = StepResult {
            at: 7,
            section: Some("extruder".into()),
            values: values(&[("pid_Kp", "23.104"), ("pid_Ki", "1.152"), ("pid_Kd", "115.840")]),
        };
        assert_eq!(results.len(), 2);
        assert_eq!(results[0], (key(HelperId::Heaters, StepId::Tune, Some("extruder")), extruder));
        assert_eq!(results[1].0, key(HelperId::Heaters, StepId::Tune, Some("heater_generic chamber")));
        assert_eq!(results[1].1.values[0], ("pid_Kp".to_owned(), "9.5".to_owned()));
    }

    #[test]
    fn an_incomplete_pid_section_is_no_result() {
        let setup = Setup::default();
        let mut watcher = watching(&setup, &PrinterStatus::default());
        let status = with_pending(vec![pending("extruder", &[("pid_Kp", "23.1"), ("pid_Ki", "1.1")])]);
        assert_eq!(watcher.observe(&setup, &status, 7), []);
    }

    #[test]
    fn save_config_clearing_the_pending_items_keeps_the_result() {
        let setup = Setup::default();
        let mut watcher = watching(&setup, &with_pending(vec![pending("probe", &[("z_offset", "0.550")])]));
        assert_eq!(watcher.observe(&setup, &PrinterStatus::default(), 20), []);
    }

    #[test]
    fn the_same_value_after_save_config_is_a_new_run() {
        let setup = Setup::default();
        let status = with_pending(vec![pending("probe", &[("z_offset", "0.550")])]);
        let mut watcher = watching(&setup, &status);
        assert_eq!(watcher.observe(&setup, &PrinterStatus::default(), 20), []);
        assert_eq!(watcher.observe(&setup, &status, 30).len(), 1, "compared with the last status, not the first");
    }

    #[test]
    fn an_aborted_run_keeps_the_old_result() {
        let setup = Setup::default();
        let mut running = with_pending(vec![pending("probe", &[("z_offset", "0.550")])]);
        running.calibration.mode = Some(CalibrationMode::ManualProbe { z: 1.0, lower: None, upper: None });
        let mut watcher = watching(&setup, &running);
        let aborted = with_pending(vec![pending("probe", &[("z_offset", "0.550")])]);
        assert_eq!(watcher.observe(&setup, &aborted, 30), []);
    }

    #[test]
    fn a_reset_after_switching_printers_starts_a_new_baseline() {
        let setup = Setup::default();
        let mut watcher = watching(&setup, &with_pending(vec![pending("probe", &[("z_offset", "0.550")])]));
        watcher.reset();
        let other_printer = with_pending(vec![pending("probe", &[("z_offset", "1.200")])]);
        assert_eq!(watcher.observe(&setup, &other_printer, 40), []);
    }

    #[test]
    fn sections_of_other_helpers_are_no_result() {
        let setup = Setup::default();
        let mut watcher = watching(&setup, &PrinterStatus::default());
        let status = with_pending(vec![
            pending("bed_mesh default", &[("points", "0.1, 0.2")]),
            pending("stepper_x", &[("position_endstop", "1")]),
            PendingSection { section: "probe".into(), options: None },
        ]);
        assert_eq!(watcher.observe(&setup, &status, 40), []);
    }

    #[test]
    fn a_pending_twist_compensation_is_an_axis_twist_result() {
        let setup = Setup::default();
        let mut watcher = watching(&setup, &with_pending(Vec::new()));
        let twist = with_pending(vec![pending("axis_twist_compensation", &[("z_compensations", "0.01, 0, -0.01")])]);
        let found = watcher.observe(&setup, &twist, 5);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, key(HelperId::BedMesh, StepId::AxisTwist, None));
        assert_eq!(found[0].1.values, values(&[("z_compensations", "0.01, 0, -0.01")]));
    }

    #[test]
    fn each_eddy_option_is_the_result_of_its_step() {
        let setup = Setup { eddy_probe: Some("btt".into()), ..Setup::default() };
        let mut watcher = watching(&setup, &PrinterStatus::default());
        let options = [("reg_drive_current", "15"), ("tap_threshold", "0.582")];
        let status = with_pending(vec![pending("probe_eddy_current btt", &options)]);
        let section = Some("probe_eddy_current btt".to_owned());
        let at = |values| StepResult { at: 50, section: section.clone(), values };
        assert_eq!(
            watcher.observe(&setup, &status, 50),
            [
                (key(HelperId::EddyProbe, StepId::DriveCurrent, None), at(values(&[("reg_drive_current", "15")]))),
                (key(HelperId::EddyProbe, StepId::TapThreshold, None), at(values(&[("tap_threshold", "0.582")]))),
            ]
        );
    }

    #[test]
    fn a_drift_calibration_keeps_its_lowest_temperature() {
        let setup = Setup { eddy_probe: Some("btt".into()), ..Setup::default() };
        let mut watcher = watching(&setup, &PrinterStatus::default());
        let options = [("drift_calibration", "\n1, 2, 3\n4, 5, 6"), ("drift_calibration_min_temp", "31.5")];
        let status = with_pending(vec![pending("temperature_probe btt", &options)]);
        let found = watcher.observe(&setup, &status, 7);
        assert_eq!(found[0].0, key(HelperId::EddyProbe, StepId::Drift, None));
        assert_eq!(found[0].1.values, values(&[("drift_calibration_min_temp", "31.5")]));
        let catalog = crate::domain::setup::catalog(&setup, &status);
        assert!(catalog.iter().any(|helper| helper.id == HelperId::EddyProbe && helper.pending));
    }

    #[test]
    fn a_new_screw_list_is_a_measure_result() {
        let setup = Setup::default();
        let mut watcher = watching(&setup, &PrinterStatus::default());
        let mut status = PrinterStatus::default();
        status.calibration.screws = vec![screw("front left", true, "00:00"), screw("rear right", false, "01:15")];

        let expected =
            StepResult { at: 60, section: None, values: values(&[("front left", "base"), ("rear right", "CW 01:15")]) };
        assert_eq!(
            watcher.observe(&setup, &status, 60),
            [(key(HelperId::Leveling, StepId::MeasureScrews, None), expected)]
        );
        assert_eq!(watcher.observe(&setup, &status, 70), [], "the same list again");
        assert_eq!(watcher.observe(&setup, &PrinterStatus::default(), 80), [], "an emptied list");
    }

    /// A mesh just measured: active, and its points waiting for `SAVE_CONFIG`.
    fn probed(profile: &str, lowest: f64, highest: f64) -> PrinterStatus {
        let mut status = with_mesh(profile, lowest, highest);
        let points = format!("{lowest}, {highest}");
        status.calibration.pending = vec![pending(&format!("bed_mesh {profile}"), &[("points", &points)])];
        status
    }

    #[test]
    fn loading_a_profile_is_no_measurement_but_an_adaptive_mesh_is() {
        let setup = Setup::default();
        let mut watcher = watching(&setup, &with_mesh("default", -0.05, 0.05));
        assert_eq!(watcher.observe(&setup, &with_mesh("textured", -0.1, 0.1), 10), [], "a loaded profile");
        assert_eq!(watcher.observe(&setup, &with_mesh("adaptive-2F3A", -0.1, 0.1), 20).len(), 1);
    }

    #[test]
    fn stored_screws_come_back_with_their_direction() {
        let result = StepResult { at: 1, section: None, values: values(&[("a", "base"), ("b", "CW 00:18")]) };
        let screws = stored_screws(&result);
        assert!(screws[0].is_base);
        assert_eq!((screws[1].clockwise, screws[1].turns.as_str()), (true, "00:18"));
        let without = StepResult { at: 1, section: None, values: values(&[("b", "00:18")]) };
        assert_eq!(stored_screws(&without), []);
    }

    #[test]
    fn a_new_mesh_is_a_measure_result_with_its_span() {
        let setup = Setup::default();
        let mut without_mesh = PrinterStatus::default();
        without_mesh.calibration.bed_mesh = Some(BedMeshState::default());
        let mut watcher = watching(&setup, &without_mesh);

        let expected =
            StepResult { at: 90, section: None, values: values(&[("profile", "default"), ("range", "0.123")]) };
        let measured = probed("default", -0.05, 0.073);
        assert_eq!(
            watcher.observe(&setup, &measured, 90),
            [(key(HelperId::BedMesh, StepId::MeasureMesh, None), expected)]
        );
        assert_eq!(watcher.observe(&setup, &measured, 95), [], "the same mesh again");
        assert_eq!(watcher.observe(&setup, &without_mesh, 99), [], "a cleared mesh");
    }

    #[test]
    fn applied_leveling_is_a_level_result() {
        let setup = Setup::default();
        let not_applied = PrinterStatus { leveling_applied: Some(false), ..PrinterStatus::default() };
        let applied = PrinterStatus { leveling_applied: Some(true), ..PrinterStatus::default() };
        let mut watcher = watching(&setup, &not_applied);

        let expected = StepResult { at: 110, section: None, values: values(&[("applied", "yes")]) };
        assert_eq!(watcher.observe(&setup, &applied, 110), [(key(HelperId::Leveling, StepId::Level, None), expected)]);
        assert_eq!(watcher.observe(&setup, &applied, 120), [], "still applied");
    }

    #[test]
    fn leveling_applied_after_an_unknown_state_is_no_result() {
        let setup = Setup::default();
        let mut watcher = watching(&setup, &PrinterStatus::default());
        let applied = PrinterStatus { leveling_applied: Some(true), ..PrinterStatus::default() };
        assert_eq!(watcher.observe(&setup, &applied, 110), [], "unknown before, not false");
    }

    #[test]
    fn a_load_cell_calibration_is_the_load_cells_and_a_z_offset_beside_it_stays_z_heights() {
        let setup = Setup { load_cells: vec!["load_cell_probe".into()], ..Setup::default() };
        let mut watcher = watching(&setup, &PrinterStatus::default());
        let calibrated = [("counts_per_gram", "73.03979"), ("reference_tare_counts", "-59803108")];
        let accepted = with_pending(vec![pending("load_cell_probe", &calibrated)]);
        let results = watcher.observe(&setup, &accepted, 120);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].0, key(HelperId::LoadCell, StepId::Calibrate, Some("load_cell_probe")));
        assert_eq!(results[0].1.values, values(&calibrated));

        let with_offset = [calibrated[0], calibrated[1], ("z_offset", "-0.100")];
        let paper_test = with_pending(vec![pending("load_cell_probe", &with_offset)]);
        let results = watcher.observe(&setup, &paper_test, 130);
        assert_eq!(results.len(), 1, "the calibration did not change");
        assert_eq!(results[0].0, key(HelperId::ZHeight, StepId::ApplyOffset, None));
        assert_eq!(results[0].1.values, values(&[("z_offset", "-0.100")]));
    }

    #[test]
    fn bed_tilt_delta_and_endstop_phase_results_come_from_their_pending_sections() {
        let setup = Setup::default();
        let mut watcher = watching(&setup, &PrinterStatus::default());
        let tilt = [("x_adjust", "0.000123"), ("y_adjust", "-0.000200"), ("z_adjust", "0.120000")];
        let results = watcher.observe(&setup, &with_pending(vec![pending("bed_tilt", &tilt)]), 140);
        assert_eq!(results[0].0, key(HelperId::Leveling, StepId::BedTilt, None));
        assert_eq!(results[0].1.values, values(&tilt));

        let delta = with_pending(vec![
            pending("printer", &[("delta_radius", "174.250000")]),
            pending("stepper_a", &[("angle", "210.1"), ("arm_length", "217.0"), ("position_endstop", "300.2")]),
            pending("delta_calibrate", &[("height0", "0.0")]),
        ]);
        let results = watcher.observe(&setup, &delta, 150);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].0, key(HelperId::Leveling, StepId::DeltaCalibrate, None));
        assert_eq!(
            results[0].1.values,
            values(&[
                ("delta_radius", "174.250000"),
                ("stepper_a.angle", "210.1"),
                ("stepper_a.arm_length", "217.0"),
                ("stepper_a.position_endstop", "300.2")
            ])
        );

        let phase = with_pending(vec![pending("endstop_phase stepper_z", &[("trigger_phase", "7/64")])]);
        let results = watcher.observe(&setup, &phase, 160);
        assert_eq!(results[0].0, key(HelperId::EndstopPhase, StepId::PhaseCalibrate, None), "the step has no target");
        let both = with_pending(vec![
            pending("endstop_phase stepper_z", &[("trigger_phase", "7/64")]),
            pending("endstop_phase stepper_z1", &[("trigger_phase", "12/64")]),
        ]);
        let results = watcher.observe(&setup, &both, 170);
        let kept = [("stepper_z".to_owned(), "7/64".to_owned()), ("stepper_z1".to_owned(), "12/64".to_owned())];
        assert_eq!(results[0].1.values, kept, "one result keeps every stepper");
    }
}
