use super::*;
use crate::domain::setup::{Helper, StepDetail, catalog, step_detail};
use crate::sources::afc::{AfcHub, AfcLane};
use crate::sources::klipper::{KlippyState, PrintState};
use serde_json::json;
use std::assert_matches;

fn unit(name: &str, first_gate: usize, encoder: bool) -> UnitCalibration {
    UnitCalibration {
        unit: name.into(),
        first_gate,
        num_gates: 2,
        gear: vec![Some(22.5), None],
        bowden: vec![Some(700.5), None],
        encoder: if encoder { vec![Some(0.9); 2] } else { Vec::new() },
        gear_per_gate: true,
        bowden_per_gate: true,
        has_bowden: true,
        has_extruder_sensor: !encoder,
    }
}

fn happy_hare(gate: i32, units: Vec<UnitCalibration>) -> PrinterStatus {
    let mmu = MmuStatus { version: "4.1.0".into(), enabled: true, gate, calibration: units, ..MmuStatus::default() };
    PrinterStatus { klippy_state: KlippyState::Ready, mmu: Some(mmu), ..PrinterStatus::default() }
}

fn afc_status(calibration: Vec<LaneCalibration>) -> PrinterStatus {
    let lanes = calibration.iter().map(|lane| AfcLane {
        name: lane.lane.clone(),
        unit: "Turtle_1".into(),
        hub: Some("Turtle_1".into()),
        prep: Some(true),
        load: Some(true),
        ..AfcLane::default()
    });
    let afc = AfcStatus {
        lanes: lanes.collect(),
        hubs: vec![AfcHub { name: "Turtle_1".into(), switch: Some(false) }],
        calibration,
        ..AfcStatus::default()
    };
    PrinterStatus { klippy_state: KlippyState::Ready, afc: Some(afc), ..PrinterStatus::default() }
}

fn lane(name: &str) -> LaneCalibration {
    LaneCalibration {
        lane: name.into(),
        lane_length: Some(80.0),
        hub_length: Some(1200.0),
        ..LaneCalibration::default()
    }
}

fn setup() -> Setup {
    let commands = REPORT_ERRORS_AS_LINES.iter().map(|command| (*command).to_owned()).collect();
    Setup { known_commands: commands, ..Setup::default() }
}

fn helper(status: &PrinterStatus) -> Option<Helper> {
    catalog(&setup(), status).into_iter().find(|helper| helper.id == HelperId::FilamentChanger)
}

fn step_ids(status: &PrinterStatus) -> Vec<StepId> {
    helper(status).map_or_default(|helper| helper.steps.iter().map(|step| step.id).collect())
}

struct Shown {
    inputs: StepInputs,
    results: SetupResults,
}

impl Shown {
    fn new() -> Self {
        Self { inputs: StepInputs::default(), results: SetupResults::default() }
    }

    fn enter(mut self, step: StepId, target: &str, input: InputId, value: f64) -> Self {
        let key = InputKey { helper: HelperId::FilamentChanger, step, target: Some(target.into()), input };
        self.inputs.0.insert(key, value);
        self
    }

    fn found(mut self, step: StepId, target: &str, at: i64, values: &[(&str, &str)]) -> Self {
        let values = values.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
        self.results.0.insert(key(step, target), StepResult { at, section: None, values });
        self
    }

    fn detail(&self, status: &PrinterStatus, step: StepId, target: &str) -> StepDetail {
        let helper = helper(status).unwrap();
        let step = helper.steps.iter().find(|candidate| candidate.id == step).unwrap();
        step_detail(&setup(), status, &helper, step, target, &self.inputs, &self.results)
    }
}

fn script(action: &StepAction) -> &str {
    match &action.command {
        Command::SetupScript { script, .. } => script,
        other => panic!("no script: {other:?}"),
    }
}

fn ready(detail: &StepDetail) -> Vec<(ActionId, &str)> {
    let open = detail.actions.iter().filter(|action| action.availability == Availability::Ready);
    open.map(|action| (action.id, script(action))).collect()
}

#[test]
fn happy_hare_has_the_steps_its_units_need() {
    use StepId::{BowdenLength, EncoderResolution, FilamentMove, GearDistance, OtherGates};
    assert_eq!(step_ids(&happy_hare(0, vec![unit("T", 0, false)])), [FilamentMove, GearDistance, BowdenLength]);
    let with_encoder = happy_hare(0, vec![unit("T", 0, false), unit("ercf", 2, true)]);
    assert_eq!(step_ids(&with_encoder), [FilamentMove, GearDistance, EncoderResolution, OtherGates, BowdenLength]);
    assert_eq!(helper(&with_encoder).unwrap().targets, ["0", "1", "2", "3"]);
    let shared = UnitCalibration { gear_per_gate: false, bowden_per_gate: false, ..unit("T", 0, false) };
    assert_eq!(helper(&happy_hare(0, vec![shared])).unwrap().targets, ["0"], "one gate stands for the unit");
}

#[test]
fn without_a_changer_there_is_no_helper() {
    assert!(helper(&PrinterStatus::default()).is_none());
    let unsupported = LaneCalibration { unsupported: true, ..lane("lane1") };
    assert!(helper(&afc_status(vec![unsupported])).is_none());
}

#[test]
fn another_selected_gate_leaves_only_its_selection() {
    let detail = Shown::new().detail(&happy_hare(1, vec![unit("T", 0, false)]), StepId::FilamentMove, "0");
    assert_eq!(detail.actions.len(), 1);
    assert_matches!(detail.actions[0].command, Command::MmuSelectGate { gate: 0 });
    assert_eq!(detail.notes, [StepNote::GateNotSelected]);
}

#[test]
fn the_same_measurement_sets_the_gear_once() {
    let status = happy_hare(0, vec![unit("T", 0, false)]);
    let gear = StepId::GearDistance;
    assert_eq!(Shown::new().detail(&status, gear, "0").notes, [StepNote::MoveFilamentFirst]);

    let moved = Shown::new().found(StepId::FilamentMove, "0", 10, &[(LENGTH_VALUE, "100")]);
    assert_eq!(moved.detail(&status, gear, "0").actions[0].availability, Availability::NeedsInput);
    let measured = moved.enter(gear, "0", InputId::MeasuredLength, 98.5);
    let detail = measured.detail(&status, gear, "0");
    assert_eq!(ready(&detail), [(ActionId::SetGear, "MMU_CALIBRATE_GEAR LENGTH=100 MEASURED=98.5")]);

    let set = measured.found(gear, "0", 20, &[(ROTATION_DISTANCE_VALUE, "22.1625")]);
    let detail = set.detail(&status, gear, "0");
    assert!(detail.actions.is_empty());
    assert_eq!(detail.notes, [StepNote::MoveFilamentFirst]);
}

#[test]
fn a_new_move_forgets_what_was_measured_before() {
    let mut shown = Shown::new().enter(StepId::GearDistance, "0", InputId::MeasuredLength, 98.5);
    shown.inputs.result_arrived(&key(StepId::FilamentMove, "1"));
    assert_eq!(shown.inputs.0.len(), 1, "another gate");
    shown.inputs.result_arrived(&key(StepId::FilamentMove, "0"));
    assert!(shown.inputs.0.is_empty());
}

#[test]
fn a_bowden_by_collision_needs_an_estimate() {
    let status = happy_hare(0, vec![unit("ercf", 0, true)]);
    let bowden = StepId::BowdenLength;
    let detail = Shown::new().detail(&status, bowden, "0");
    assert_eq!(ready(&detail), [(ActionId::BowdenByHand, "MMU_CALIBRATE_BOWDEN MANUAL=1")]);
    let detail = Shown::new().enter(bowden, "0", InputId::BowdenEstimate, 650.0).detail(&status, bowden, "0");
    assert_eq!(ready(&detail)[0], (ActionId::MeasureBowden, "MMU_CALIBRATE_BOWDEN BOWDEN_LENGTH=650"));

    let with_sensor = happy_hare(0, vec![unit("T", 0, false)]);
    let detail = Shown::new().detail(&with_sensor, bowden, "0");
    assert!(detail.inputs.is_empty());
    assert_eq!(ready(&detail)[0], (ActionId::MeasureBowden, "MMU_CALIBRATE_BOWDEN"));
}

#[test]
fn loaded_filament_blocks_the_bowden() {
    let mut status = happy_hare(0, vec![unit("T", 0, false)]);
    status.mmu.as_mut().unwrap().filament_pos = 10;
    let detail = Shown::new().detail(&status, StepId::BowdenLength, "0");
    assert!(ready(&detail).is_empty());
    assert_eq!(detail.notes, [StepNote::ChangerLoaded]);
}

#[test]
fn the_first_gate_is_the_reference_of_the_others() {
    let status = happy_hare(0, vec![unit("ercf", 0, true)]);
    let first = Shown::new().detail(&status, StepId::OtherGates, "0");
    assert_eq!(ready(&first), [(ActionId::MeasureGates, "MMU_CALIBRATE_GATE ALL=1 UNIT=ercf")]);
    let second = Shown::new().detail(&status, StepId::OtherGates, "1");
    assert_eq!(ready(&second)[0], (ActionId::MeasureGate, "MMU_CALIBRATE_GATE GATE=1"), "needs no selection");
    assert_eq!(second.computed, [(ROTATION_DISTANCE_VALUE.to_owned(), String::new())], "not calibrated");
}

#[test]
fn a_print_locks_the_changer_and_a_pause_does_not() {
    let mut status = happy_hare(0, vec![unit("T", 0, false)]);
    status.job.state = PrintState::Printing;
    let detail = Shown::new().detail(&status, StepId::FilamentMove, "0");
    assert_matches!(detail.actions[0].availability, Availability::Locked(_));
    status.job.state = PrintState::Paused;
    assert_eq!(ready(&Shown::new().detail(&status, StepId::FilamentMove, "0")).len(), 1);
}

#[test]
fn afc_measures_lane_bowden_and_td1() {
    let status = afc_status(vec![LaneCalibration { has_td1: true, ..lane("lane1") }, lane("lane2")]);
    assert_eq!(step_ids(&status), [StepId::LaneLength, StepId::BowdenLength, StepId::Td1Length]);
    let scripts = |step| {
        let detail = Shown::new().detail(&status, step, "lane1");
        ready(&detail).into_iter().map(|(_, script)| script.to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(scripts(StepId::LaneLength), ["CALIBRATE_AFC LANE=lane1", "CALIBRATE_AFC LANE=all UNIT=Turtle_1"]);
    assert_eq!(scripts(StepId::BowdenLength), ["CALIBRATE_AFC BOWDEN=lane1"]);
    assert_eq!(scripts(StepId::Td1Length), ["CALIBRATE_AFC TD1=lane1 DISTANCE=50"]);
    let other = Shown::new().detail(&status, StepId::Td1Length, "lane2");
    assert_eq!((other.actions.len(), other.notes), (0, vec![StepNote::NotForThisLane]));
}

#[test]
fn only_what_ejects_or_takes_all_lanes_asks_first() {
    let status = afc_status(vec![lane("lane1"), LaneCalibration { ejects: true, ..lane("lane2") }]);
    let asks = |target| {
        let detail = Shown::new().detail(&status, StepId::LaneLength, target);
        detail.actions.iter().map(|action| action.confirm).collect::<Vec<_>>()
    };
    assert_eq!((asks("lane1"), asks("lane2")), (vec![false, true], vec![true, true]));
}

#[test]
fn a_direct_lane_has_only_its_way_to_the_toolhead() {
    let status = afc_status(vec![LaneCalibration { direct: true, hub_length: None, ..lane("lane1") }]);
    assert_eq!(step_ids(&status), [StepId::BowdenLength]);
    let detail = Shown::new().detail(&status, StepId::BowdenLength, "lane1");
    assert_eq!(detail.computed, [(LANE_VALUE.to_owned(), "80.0".to_owned())]);
    assert!(detail.notes.is_empty());
}

#[test]
fn afc_steps_are_blocked_where_afc_refuses() {
    let refusal = |change: fn(&mut AfcStatus)| {
        let mut status = afc_status(vec![lane("lane1")]);
        change(status.afc.as_mut().unwrap());
        let detail = Shown::new().detail(&status, StepId::LaneLength, "lane1");
        assert!(ready(&detail).is_empty());
        detail.notes
    };
    assert_eq!(refusal(|afc| afc.current_load = Some("lane1".into())), [StepNote::ChangerLoaded]);
    assert_eq!(refusal(|afc| afc.lanes[0].load = Some(false)), [StepNote::LaneNotLoaded]);
    assert_eq!(refusal(|afc| afc.hubs[0].switch = Some(true)), [StepNote::HubNotClear]);
}

#[test]
fn the_value_before_shows_only_beside_the_one_it_belongs_to() {
    let values = [(LANE_VALUE, "80.0"), (BEFORE_VALUE, "60")];
    let shown = Shown::new().found(StepId::LaneLength, "lane1", 5, &values);
    let names = |status: &PrinterStatus| {
        let detail = shown.detail(status, StepId::LaneLength, "lane1");
        detail.computed.into_iter().map(|(name, _)| name).collect::<Vec<_>>()
    };
    assert_eq!(names(&afc_status(vec![lane("lane1")])), [LANE_VALUE, BEFORE_VALUE]);
    let changed_since = LaneCalibration { lane_length: Some(91.0), ..lane("lane1") };
    assert_eq!(names(&afc_status(vec![changed_since])), [LANE_VALUE]);
}

#[test]
fn the_td1_length_comes_from_the_last_run() {
    let status = afc_status(vec![LaneCalibration { has_td1: true, ..lane("lane1") }]);
    assert!(Shown::new().detail(&status, StepId::Td1Length, "lane1").computed.is_empty());
    let values = [(TD1_VALUE, "900.5"), (BEFORE_VALUE, "880")];
    let shown = Shown::new().found(StepId::Td1Length, "lane1", 5, &values);
    assert_eq!(shown.detail(&status, StepId::Td1Length, "lane1").computed.len(), 2);
}

#[test]
fn the_way_back_to_the_hub_goes_once_it_is_clear() {
    let reset = HubReset { lane: "lane1".into(), script: "AFC_LANE_RESET LANE=lane1 DISTANCE=50".into() };
    let mut status = afc_status(vec![lane("lane1")]);
    assert!(back_to_hub(&reset, &status).is_none());
    status.afc.as_mut().unwrap().hubs[0].switch = Some(true);
    assert_eq!(script(&back_to_hub(&reset, &status).unwrap()), reset.script);
}

#[test]
fn happy_hare_results_come_from_the_saved_values_of_the_gate() {
    let status = json!({
        "mmu": { "gate": 1 },
        "mmu_machine": { "num_units": 1, "unit_0": { "name": "T", "first_gate": 0, "num_gates": 2,
            "variable_rotation_distances": true, "variable_bowden_lengths": true, "require_bowden_move": true } },
        "save_variables": { "variables": {
            "mmu_t_gear_rotation_distances": [22.5, 21.25], "mmu_t_bowden_lengths": [700.5, 712.0] } }
    });
    let result = |command: &str, script: &str| gate_result(command, script, &status, 7);
    let (found, values) = result(mmu::CALIBRATE_GEAR, "MMU_CALIBRATE_GEAR LENGTH=100 MEASURED=99.0").unwrap();
    assert_eq!((found, values.value(ROTATION_DISTANCE_VALUE)), (key(StepId::GearDistance, "1"), Some("21.2500")));
    let (found, _) = result(mmu::CALIBRATE_GATE, "MMU_CALIBRATE_GATE GATE=0").unwrap();
    assert_eq!(found, key(StepId::OtherGates, "0"));
    assert!(result(mmu::CALIBRATE_GATE, "MMU_CALIBRATE_GATE ALL=1 UNIT=T").is_none(), "no single gate");
    let (_, moved) = result(mmu::TEST_MOVE, "MMU_TEST_MOVE MOVE=100 GRIP=1").unwrap();
    assert_eq!(moved.number(LENGTH_VALUE), Some(100.0));
}

#[test]
fn afc_results_come_from_its_answer() {
    let answer = ["lane1 dist_hub: New: 155.0 Old: 80", "Saved dist_hub"];
    let (found, result) = lane_result("CALIBRATE_AFC LANE=lane1", &answer, 7).unwrap();
    assert_eq!(found, key(StepId::LaneLength, "lane1"));
    assert_eq!((result.value(LANE_VALUE), result.value(BEFORE_VALUE)), (Some("155.0"), Some("80")));
    let answer = [" afc_unload_bowden_length: New: 1.0 Old: 2", " afc_bowden_length: New: 1210.5 Old: 1200"];
    let (_, result) = lane_result("CALIBRATE_AFC BOWDEN=lane1", &answer, 7).unwrap();
    assert_eq!(result.value(HUB_BOWDEN_VALUE), Some("1210.5"), "not the unload length");
    assert!(lane_result("CALIBRATE_AFC LANE=all UNIT=T", &["lane1 dist_hub: New: 155.0 Old: 80"], 7).is_none());
    assert!(lane_result("CALIBRATE_AFC LANE=lane1", &["done"], 7).is_none());
}

#[test]
fn parameters_are_read_by_their_whole_name() {
    let script = "MMU_CALIBRATE_GATE ALL=1 UNIT=\"Box Turtle\"\nOTHER GATE=3";
    assert_eq!((parameter(script, "unit"), parameter(script, "ALL")), (Some("Box Turtle"), Some("1")));
    assert_eq!(parameter(script, "GATE"), None, "only the first line counts");
    assert_eq!(parameter("X MANUAL_GATE=2", "GATE"), None);
}
