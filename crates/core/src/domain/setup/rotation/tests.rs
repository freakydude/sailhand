use super::*;
use crate::commands::{Command, SetupEffect};
use crate::domain::macro_runs::{MacroRun, MacroRuns, RunOutcome, StatusAfter};
use crate::domain::setup::{
    ActionId, Availability, HelperId, InputId, InputKey, ResultKey, SetupResults, StepAction, StepDetail, StepId,
    StepInputs, StepNote, StepResult, catalog, run_result, step_detail,
};
use crate::sources::PrinterStatus;
use crate::sources::afc::AfcStatus;
use crate::sources::happy_hare::{MmuStatus, UnitCalibration};
use crate::sources::klipper::{ExtruderConfig, Heater, KlippyState, LaneDrive, PrintState, Setup};
use crate::sources::moonraker_server::gcode_store::{ConsoleKind, ConsoleLine};
use serde_json::json;
use std::assert_matches;

const USED: f64 = 22.679;
const ROTATION_DISTANCE_COMMAND: &str = "SET_EXTRUDER_ROTATION_DISTANCE";

fn setup() -> Setup {
    Setup {
        extruders: vec![ExtruderConfig {
            name: "extruder".into(),
            rotation_distance: USED,
            max_extrude_only_mm: 500.0,
        }],
        known_commands: ["MMU_CALIBRATE_GEAR".to_owned()].into_iter().collect(),
        ..Setup::default()
    }
}

fn with_force_move(setup: Setup) -> Setup {
    Setup { force_move: true, ..setup }
}

fn with_lane(setup: Setup) -> Setup {
    let lane = LaneDrive { lane: "lane1".into(), section: "AFC_stepper lane1".into(), rotation_distance: 4.65 };
    Setup { lane_drives: vec![lane], ..setup }
}

fn hot() -> PrinterStatus {
    let mut status = PrinterStatus { klippy_state: KlippyState::Ready, ..PrinterStatus::default() };
    status.extruder.can_extrude = true;
    status.motion.extrude_factor = 1.0;
    status
}

fn unit() -> UnitCalibration {
    UnitCalibration {
        unit: "T".into(),
        num_gates: 2,
        gear: vec![Some(USED), None],
        encoder: vec![Some(0.9); 2],
        gear_per_gate: true,
        ..UnitCalibration::default()
    }
}

fn gates(selected: i32, unit: UnitCalibration) -> PrinterStatus {
    let mmu = MmuStatus {
        version: "4.1.0".into(),
        enabled: true,
        gate: selected,
        calibration: vec![unit],
        ..MmuStatus::default()
    };
    PrinterStatus { mmu: Some(mmu), ..hot() }
}

#[derive(Default)]
struct Shown {
    inputs: StepInputs,
    results: SetupResults,
}

impl Shown {
    fn enter(mut self, target: &str, input: InputId, value: f64) -> Self {
        let key =
            InputKey { helper: HelperId::RotationDistance, step: StepId::Measure, target: Some(target.into()), input };
        self.inputs.numbers.insert(key, value);
        self
    }

    /// Measured over 450 mm with the mark at 470 mm.
    fn measured(mut self, target: &str, used: Option<f64>, left: f64) -> Self {
        let row = Measurement { used, mark: 470.0, length: 450.0, left: Some(left), ..Measurement::default() };
        self.inputs.measurements.add(target, row);
        self
    }

    fn found(mut self, key: ResultKey, at: i64, value: &str) -> Self {
        let values = vec![(ROTATION_DISTANCE_VALUE.to_owned(), value.to_owned())];
        self.results.0.insert(key, StepResult { at, section: None, values });
        self
    }

    fn detail(&self, setup: &Setup, status: &PrinterStatus, target: &str) -> StepDetail {
        let helpers = catalog(setup, status);
        let helper = helpers.iter().find(|helper| helper.id == HelperId::RotationDistance).unwrap();
        let step = helper.steps.iter().find(|step| step.id == StepId::Measure).unwrap();
        step_detail(setup, status, helper, step, target, &self.inputs, &self.results)
    }
}

fn long(target: &str) -> Shown {
    let mut shown = Shown::default().enter(target, InputId::ExtrudeLength, 450.0);
    shown.inputs.measure_speed = Some(5.0);
    shown
}

fn script(action: &StepAction) -> &str {
    match &action.command {
        Command::SetupScript { script, .. } => script,
        other => panic!("no script: {other:?}"),
    }
}

fn action(detail: &StepDetail, id: ActionId) -> &StepAction {
    detail.actions.iter().find(|action| action.id == id).unwrap_or_else(|| panic!("no {id:?} in {detail:?}"))
}

fn run_of(script: &str, answer: &str, status: Option<StatusAfter>) -> MacroRun {
    let mut runs = MacroRuns::default();
    runs.start(1, script, 0.0);
    for line in answer.lines() {
        runs.add_line(&ConsoleLine { kind: ConsoleKind::Response, message: line.into(), time: 1.0 });
    }
    runs.finish(1, None, 2.0, status);
    runs.last(script.split_whitespace().next().unwrap()).unwrap().clone()
}

#[test]
fn gears_are_the_extruders_then_the_gates_or_lanes() {
    let names = |setup: &Setup, status: &PrinterStatus| -> Vec<String> {
        gears(setup, status).into_iter().map(|(target, _)| target).collect()
    };
    assert_eq!(names(&setup(), &gates(0, unit())), ["extruder", "0", "1"]);
    let shared = UnitCalibration { gear_per_gate: false, ..unit() };
    assert_eq!(names(&setup(), &gates(0, shared)), ["extruder", "0"], "one gate stands for the unit");
    assert_eq!(names(&with_lane(setup()), &hot()), ["extruder", "lane1"]);
    assert!(catalog(&Setup::default(), &hot()).iter().all(|helper| helper.id != HelperId::RotationDistance));
}

#[test]
fn a_hot_extruder_extrudes_through_the_nozzle() {
    let detail = long("extruder").detail(&setup(), &hot(), "extruder");
    let extrude = action(&detail, ActionId::Extrude);
    assert_eq!((&extrude.availability, extrude.confirm), (&Availability::Ready, false));
    let sent = script(extrude);
    assert!(sent.starts_with("SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder\n"), "{sent}");
    assert!(sent.contains("G1 E450 F300") && sent.ends_with("\nM400"), "{sent}");
    let length = detail.inputs.iter().find(|input| input.id == InputId::ExtrudeLength).unwrap();
    assert_eq!(length.max, Some(500.0), "Klipper's whole limit");
}

#[test]
fn a_cold_extruder_needs_force_move_and_asks_first() {
    let cold = PrinterStatus { klippy_state: KlippyState::Ready, ..PrinterStatus::default() };
    let detail = long("extruder").detail(&with_force_move(setup()), &cold, "extruder");
    let extrude = action(&detail, ActionId::ExtrudeCold);
    assert!(extrude.confirm);
    assert_eq!(
        script(extrude),
        "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder\nFORCE_MOVE STEPPER=extruder DISTANCE=450 VELOCITY=5"
    );

    let detail = long("extruder").measured("extruder", Some(USED), 41.5).detail(&setup(), &cold, "extruder");
    assert_eq!(action(&detail, ActionId::Extrude).availability, Availability::Blocked);
    assert_eq!(action(&detail, ActionId::SetRotation).availability, Availability::Ready, "setting needs no heat");
    assert_eq!(detail.notes[0], StepNote::ColdNeedsHeat);
}

#[test]
fn a_gate_moves_and_saves_with_happy_hare() {
    let shown = long("0").measured("0", Some(USED), 41.5).measured("0", Some(USED), 42.0);
    let detail = shown.detail(&setup(), &gates(0, unit()), "0");
    assert_eq!(script(action(&detail, ActionId::Extrude)), "MMU_TEST_MOVE MOVE=450 SPEED=5 GRIP=1");
    let save = action(&detail, ActionId::SaveRotation);
    assert_eq!(script(save), "MMU_CALIBRATE_GEAR LENGTH=450.00 MEASURED=428.25");
    let rotation = detail.rotation.as_ref().unwrap();
    assert_eq!((rotation.used, rotation.new, rotation.section.clone()), (Some(USED), Some(21.583), None));
}

#[test]
fn a_gate_that_is_not_calibrated_can_be_saved_without_a_new_value_to_show() {
    let shown = long("1").measured("1", None, 41.5);
    let detail = shown.detail(&setup(), &gates(1, unit()), "1");
    assert_eq!(action(&detail, ActionId::SaveRotation).availability, Availability::Ready);
    assert_eq!(detail.rotation, Some(RotationChange::default()));
}

#[test]
fn a_lane_moves_by_force_move_or_at_afcs_speed_and_is_never_saved() {
    let detail = long("lane1").detail(&with_force_move(with_lane(setup())), &hot(), "lane1");
    assert_eq!(
        script(action(&detail, ActionId::Extrude)),
        "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=lane1\nFORCE_MOVE STEPPER=\"AFC_stepper lane1\" DISTANCE=450 VELOCITY=5"
    );
    let shown = long("lane1").measured("lane1", Some(4.65), 41.5);
    let detail = shown.detail(&with_lane(setup()), &hot(), "lane1");
    assert_eq!(
        script(action(&detail, ActionId::Extrude)),
        "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=lane1\nLANE_MOVE LANE=lane1 DISTANCE=450"
    );
    assert_eq!((detail.speed, detail.actions.len()), (None, 1));
    assert_eq!(detail.notes, [StepNote::RotationIntoConfig, StepNote::RotationMeasureAgain]);
    assert_eq!(detail.rotation.as_ref().unwrap().section.as_deref(), Some("AFC_stepper lane1"));
}

#[test]
fn one_measurement_is_enough_to_set_the_extruder() {
    let nothing = long("extruder").detail(&setup(), &hot(), "extruder");
    assert_eq!(action(&nothing, ActionId::SetRotation).availability, Availability::NeedsInput);
    assert_eq!(nothing.notes, [StepNote::MarkFilament]);

    let shown = long("extruder").measured("extruder", Some(USED), 41.5);
    let mut status = hot();
    let detail = shown.detail(&setup(), &status, "extruder");
    let set = action(&detail, ActionId::SetRotation);
    assert_eq!(script(set), "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder DISTANCE=21.595");
    assert_matches!(&set.command, Command::SetupScript { effect: SetupEffect::Heats, .. });
    assert_eq!(set.availability, Availability::Ready);
    assert_eq!(detail.notes, [StepNote::RotationNotSaved, StepNote::RotationMeasureAgain]);

    status.job.state = PrintState::Paused;
    let paused = shown.detail(&setup(), &status, "extruder");
    assert_matches!(action(&paused, ActionId::SetRotation).availability, Availability::Locked(_));
}

#[test]
fn a_set_value_can_be_set_again_until_the_config_has_it() {
    let shown = long("extruder").found(result_key("extruder"), 5, "21.583000");
    let detail = shown.detail(&setup(), &hot(), "extruder");
    let again = action(&detail, ActionId::SetRotationAgain);
    assert_eq!(script(again), "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder DISTANCE=21.583");
    assert_eq!(detail.rotation.as_ref().unwrap().new, Some(21.583));

    let mut configured = setup();
    configured.extruders[0].rotation_distance = 21.5829;
    let detail = shown.detail(&configured, &hot(), "extruder");
    assert_eq!(detail.rotation.as_ref().unwrap().new, None);
    assert_eq!(action(&detail, ActionId::SetRotation).availability, Availability::NeedsInput);
}

#[test]
fn the_mark_follows_the_length_until_it_is_entered() {
    let mark_and_extrude = |shown: Shown| {
        let detail = shown.detail(&setup(), &hot(), "extruder");
        let mark = detail.inputs.iter().find(|input| input.id == InputId::MarkAt).unwrap().value;
        (mark, action(&detail, ActionId::Extrude).availability.clone())
    };
    assert_eq!(mark_and_extrude(Shown::default()), (Some(120.0), Availability::Ready));
    assert_eq!(mark_and_extrude(long("extruder")), (Some(470.0), Availability::Ready));
    let short = long("extruder").enter("extruder", InputId::MarkAt, 440.0);
    assert_eq!(mark_and_extrude(short), (Some(440.0), Availability::NeedsInput), "the mark would run through");
}

#[test]
fn a_length_that_cannot_be_extruded_says_why() {
    let notes = |shown: Shown, status: &PrinterStatus, target| shown.detail(&setup(), status, target).notes;
    let extruder = |length| Shown::default().enter("extruder", InputId::ExtrudeLength, length);
    assert_eq!(notes(extruder(500.0), &hot(), "extruder"), [StepNote::MarkFilament]);
    assert_eq!(notes(extruder(501.0), &hot(), "extruder"), [StepNote::LengthOverLimit]);
    let near = extruder(450.0).enter("extruder", InputId::MarkAt, 120.0);
    assert_eq!(notes(near, &hot(), "extruder"), [StepNote::MarkWithinLength]);
    let far = extruder(100.0).enter("extruder", InputId::MarkAt, 1001.0);
    assert_eq!(notes(far, &hot(), "extruder"), [StepNote::MarkTooFar]);
    for length in [50.0, 501.0] {
        let gate = Shown::default().enter("0", InputId::ExtrudeLength, length);
        assert_eq!(notes(gate, &gates(0, unit()), "0"), [StepNote::LengthOutOfRange], "not Klipper's limit");
    }
}

#[test]
fn the_speed_starts_slow_only_through_a_hot_nozzle() {
    let speed = |setup: &Setup, status: &PrinterStatus, target| Shown::default().detail(setup, status, target).speed;
    assert_eq!(speed(&setup(), &hot(), "extruder"), Some(1.0));
    assert_eq!(speed(&setup(), &gates(0, unit()), "0"), Some(5.0));
}

#[test]
fn only_an_extruder_is_heated() {
    assert!(step_applies(&setup(), StepId::Heat, "extruder"));
    assert!(!step_applies(&setup(), StepId::Heat, "0"));
    assert!(step_applies(&setup(), StepId::Measure, "0"));
}

#[test]
fn heating_needs_a_temperature_the_nozzle_extrudes_at() {
    let mut status = hot();
    let heater =
        Heater { object: "extruder".into(), min_extrude_temp: Some(180.0), max_temp: Some(300.0), ..Heater::default() };
    status.heaters = vec![heater];
    let heat = |inputs: &StepInputs| {
        let mut detail = StepDetail::default();
        rotation_detail(&setup(), &status, StepId::Heat, "extruder", inputs, &SetupResults::default(), &mut detail);
        detail
    };
    let mut inputs = StepInputs::default();
    let detail = heat(&inputs);
    assert_eq!((detail.inputs[0].min, detail.inputs[0].max), (Some(180.0), Some(300.0)));
    assert_eq!(detail.actions[0].availability, Availability::NeedsInput);
    assert_eq!(script(&detail.actions[1]), "M104 T0 S0");
    let input = InputId::ExtrudeTemperature;
    let key =
        InputKey { helper: HelperId::RotationDistance, step: StepId::Heat, target: Some("extruder".into()), input };
    inputs.numbers.insert(key, 230.0);
    assert_eq!(script(&heat(&inputs).actions[0]), "M104 T0 S230");
}

#[test]
fn another_gate_or_extruder_is_not_turned() {
    let detail = long("0").measured("0", Some(USED), 41.5).detail(&setup(), &gates(1, unit()), "0");
    assert_eq!((detail.actions.len(), &detail.notes), (1, &vec![StepNote::GateNotSelected]));
    assert_matches!(detail.actions[0].command, Command::MmuSelectGate { gate: 0 });

    let mut other = setup();
    other.extruders[0].name = "extruder1".into();
    let detail = long("extruder1").detail(&other, &hot(), "extruder1");
    assert_eq!(detail.notes, [StepNote::ExtruderNotActive]);
    assert!(detail.actions.iter().all(|action| action.availability != Availability::Ready));
}

#[test]
fn after_saving_a_gate_its_encoder_is_calibrated_again() {
    let encoder = |gate: &str| ResultKey {
        helper: HelperId::FilamentChanger,
        step: StepId::EncoderResolution,
        target: Some(gate.to_owned()),
    };
    let saved = long("0").found(result_key("0"), 10, "21.5830");
    assert_eq!(
        saved.detail(&setup(), &gates(0, unit()), "0").notes,
        [StepNote::MarkFilament, StepNote::CalibrateEncoderNext]
    );
    let calibrated = saved.found(encoder("1"), 20, "0.9");
    assert_eq!(calibrated.detail(&setup(), &gates(0, unit()), "0").notes, [StepNote::MarkFilament]);
}

#[test]
fn a_finished_move_is_a_measurement() {
    let script = "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder\nSAVE_GCODE_STATE NAME=x\nM83\nG1 E450 F300\n\
                  RESTORE_GCODE_STATE NAME=x\nM400";
    let run = run_of(script, "// Extruder 'extruder' rotation distance set to 22.679000", None);
    let expected = MeasuredRun { target: "extruder".into(), used: Some(USED), length: 450.0, encoder_after: None };
    assert_eq!(measured_run(&run), Some(expected));
    assert!(run_result(&run, &SetupResults::default(), 1).is_none(), "nothing was set");

    let forced = "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=lane1\n\
                  FORCE_MOVE STEPPER=\"AFC_stepper lane1\" DISTANCE=450 VELOCITY=5";
    let run = run_of(forced, "// Extruder 'lane1' rotation distance set to 4.650000", None);
    let measured = measured_run(&run).unwrap();
    assert_eq!((measured.target.as_str(), measured.length), ("lane1", 450.0));
    let unknown = "// Extruder 'lane1' rotation distance set to 4.650000\n// Unknown command:\"FORCE_MOVE\"";
    assert_eq!(measured_run(&run_of(forced, unknown, None)), None);
}

#[test]
fn a_move_of_a_gate_takes_its_values_from_the_status() {
    let status = json!({
        "mmu": { "gate": 1, "encoder": { "encoder_pos": 461.8 } },
        "mmu_machine": { "num_units": 1, "unit_0": { "name": "T", "first_gate": 0, "num_gates": 2 } },
        "save_variables": { "variables": { "mmu_t_gear_rotation_distances": [22.5, 21.25] } }
    });
    let run = run_of("MMU_TEST_MOVE MOVE=450 SPEED=5 GRIP=1", "Moved 450.00mm", Some(status));
    let expected = MeasuredRun { target: "1".into(), used: Some(21.25), length: 450.0, encoder_after: Some(461.8) };
    assert_eq!(measured_run(&run), Some(expected));
}

#[test]
fn a_move_afc_refuses_is_a_failed_run() {
    let script = "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=lane1\nLANE_MOVE LANE=lane1 DISTANCE=450";
    let answer = "// Extruder 'lane1' rotation distance set to 4.650000\n!! Cannot move lane while printer is printing";
    let run = run_of(script, answer, None);
    assert_matches!(&run.outcome, RunOutcome::Failed(reason) if reason.contains("while printer is printing"));
    assert_eq!(measured_run(&run), None);
}

#[test]
fn a_value_set_or_saved_is_the_result_and_ends_the_rows_of_its_gear() {
    let answer = "// Extruder 'extruder' rotation distance set to 21.583000";
    let run = run_of("SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder DISTANCE=21.583", answer, None);
    assert_eq!(measured_run(&run), None);
    let (key, result) = run_result(&run, &SetupResults::default(), 7).unwrap();
    assert_eq!((&key, result.number(ROTATION_DISTANCE_VALUE)), (&result_key("extruder"), Some(21.583)));

    let mut inputs = Shown::default().measured("extruder", Some(USED), 41.5).measured("0", Some(USED), 41.5).inputs;
    inputs.result_arrived(&key);
    assert_eq!((inputs.measurements.of("extruder").len(), inputs.measurements.of("0").len()), (0, 1));
}

fn encoder_at(position: f64, status: &mut PrinterStatus) {
    status.mmu.as_mut().unwrap().encoder_position = Some(position);
}

impl Shown {
    /// Presses the button at the gear and returns the script that goes out.
    fn press(&mut self, id: ActionId, setup: &Setup, status: &PrinterStatus, target: &str) -> String {
        let detail = self.detail(setup, status, target);
        let action = action(&detail, id);
        assert_eq!(action.availability, Availability::Ready);
        self.inputs.rotation_sent(action, &detail, target, status);
        script(action).to_owned()
    }

    fn rows(&self, target: &str) -> &[Measurement] {
        self.inputs.measurements.of(target)
    }
}

const ANSWER: &str = "// Extruder 'extruder' rotation distance set to 22.679000";

#[test]
fn a_row_keeps_the_mark_it_was_started_with_and_counts_once() {
    let mut shown = long("extruder");
    let sent = shown.press(ActionId::Extrude, &setup(), &hot(), "extruder");
    shown = shown.enter("extruder", InputId::MarkAt, 500.0);
    let run = run_of(&sent, ANSWER, None);

    assert!(shown.inputs.rotation_run_ended(&run));
    assert!(!shown.inputs.rotation_run_ended(&run), "started elsewhere, as far as this display knows");

    let expected = Measurement { id: 1, used: Some(USED), mark: 470.0, length: 450.0, ..Measurement::default() };
    assert_eq!(shown.rows("extruder"), [expected]);
}

#[test]
fn a_failed_or_refused_extrusion_gives_no_row_and_frees_the_gears() {
    let failed = |script: &str| {
        let mut runs = MacroRuns::default();
        runs.start(1, script, 0.0);
        runs.finish(1, Some("Extrude below minimum temp".into()), 2.0, None);
        runs.last(ROTATION_DISTANCE_COMMAND).unwrap().clone()
    };
    let ends: [fn(&mut StepInputs, &MacroRun, &Command); 3] = [
        |inputs, run, _| assert!(inputs.rotation_run_ended(run)),
        |inputs, _, command| assert!(inputs.rotation_refused(command)),
        |inputs, _, _| inputs.rotation_cut_off(),
    ];
    for end in ends {
        let mut shown = long("extruder");
        let command = action(&shown.detail(&setup(), &hot(), "extruder"), ActionId::Extrude).command.clone();
        let sent = shown.press(ActionId::Extrude, &setup(), &hot(), "extruder");
        end(&mut shown.inputs, &failed(&sent), &command);
        assert!(shown.rows("extruder").is_empty());
        assert_eq!(shown.inputs.underway, None);
    }
}

#[test]
fn another_run_leaves_what_is_underway_alone() {
    let mut shown = long("extruder");
    let sent = shown.press(ActionId::Extrude, &setup(), &hot(), "extruder");
    assert!(!shown.inputs.rotation_run_ended(&run_of("M104 T0 S0", "", None)));
    assert!(shown.inputs.rotation_run_ended(&run_of(&sent, ANSWER, None)));
    assert_eq!(shown.rows("extruder").len(), 1);
}

#[test]
fn while_a_gear_runs_no_other_one_is_turned_or_set() {
    let status = gates(0, unit());
    let mut shown = long("extruder").measured("extruder", Some(USED), 41.5).measured("0", Some(USED), 41.5);
    shown.press(ActionId::Extrude, &setup(), &status, "extruder");

    for target in ["extruder", "0", "1"] {
        let detail = shown.detail(&setup(), &status, target);
        assert!(detail.actions.iter().all(|action| action.availability != Availability::Ready), "{target}");
        assert_eq!(detail.notes == [StepNote::OtherGearRuns], target != "extruder", "{target}");
    }
}

#[test]
fn the_encoder_counts_only_if_it_moved() {
    for (after, counted) in [(461.8, Some(449.8)), (12.0, None)] {
        let mut status = gates(0, unit());
        encoder_at(12.0, &mut status);
        let mut shown = long("0");
        let sent = shown.press(ActionId::Extrude, &setup(), &status, "0");
        let answer = json!({ "mmu": { "gate": 0, "encoder": { "encoder_pos": after } } });
        assert!(shown.inputs.rotation_run_ended(&run_of(&sent, "Moved", Some(answer))));
        let encoder = shown.rows("0")[0].encoder.map(|mm| (mm * 10.0).round() / 10.0);
        assert_eq!(encoder, counted, "{after}");
    }
}

#[test]
fn a_gate_is_never_corrected_by_rows_of_another_value() {
    let shown = long("0").measured("0", Some(USED), 41.5);
    let saved_elsewhere = UnitCalibration { gear: vec![Some(21.6), None], ..unit() };
    let detail = shown.detail(&setup(), &gates(0, saved_elsewhere), "0");
    assert!(detail.measurements.is_empty());
    assert_eq!(action(&detail, ActionId::SaveRotation).availability, Availability::NeedsInput);
    assert_eq!(detail.rotation, Some(RotationChange { used: Some(21.6), new: None, section: None }));
}

#[test]
fn a_save_is_never_applied_twice() {
    // Saved, but the status with the new value could not be read.
    let mut shown = long("0").measured("0", Some(USED), 41.5);
    let sent = shown.press(ActionId::SaveRotation, &setup(), &gates(0, unit()), "0");
    assert!(shown.inputs.rotation_run_ended(&run_of(&sent, "", None)));
    assert!(shown.rows("0").is_empty());

    // The answer got lost: rows of a gate without a value could not show that it has one now.
    for (target, gate, used, kept) in [("0", 0, Some(USED), 1), ("1", 1, None, 0)] {
        let mut shown = long(target).measured(target, used, 41.5);
        shown.press(ActionId::SaveRotation, &setup(), &gates(gate, unit()), target);
        shown.inputs.rotation_cut_off();
        assert_eq!(shown.rows(target).len(), kept, "{target}");
    }
}

#[test]
fn loaded_filament_is_pushed_on() {
    let mut status = gates(0, unit());
    status.mmu.as_mut().unwrap().filament_pos = 10;
    let detail = long("0").detail(&setup(), &status, "0");
    assert_eq!(detail.notes, [StepNote::MovePushesOn, StepNote::MarkFilament]);
    assert_eq!(action(&detail, ActionId::Extrude).availability, Availability::Ready, "a hint, no lock");

    let afc = |lane: &str| AfcStatus { current_load: Some(lane.into()), ..AfcStatus::default() };
    for (loaded, hint) in [("lane1", true), ("lane2", false)] {
        let status = PrinterStatus { afc: Some(afc(loaded)), ..hot() };
        let detail = long("lane1").detail(&with_lane(setup()), &status, "lane1");
        assert_eq!(detail.notes.contains(&StepNote::MovePushesOn), hint, "{loaded}");
    }
}

#[test]
fn the_length_stays_within_what_klipper_checks() {
    let shown = Shown::default().enter("extruder", InputId::ExtrudeLength, 500.0);
    let detail = shown.detail(&setup(), &hot(), "extruder");
    assert!(script(action(&detail, ActionId::Extrude)).contains("G1 E499.99 "), "not above it by a rounding error");

    let mut status = hot();
    status.motion.extrude_factor = 1.25;
    let detail = shown.detail(&setup(), &status, "extruder");
    let length = detail.inputs.iter().find(|input| input.id == InputId::ExtrudeLength).unwrap();
    assert_eq!(length.max, Some(399.0), "checked after the flow factor");
}
