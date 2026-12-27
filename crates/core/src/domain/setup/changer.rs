//! The filament changer helper: the lengths and the gear of Happy Hare's gates and of AFC's lanes. Both projects write
//! what they measured into their own files at once, so there is no `SAVE_CONFIG` step.
//!
//! Sources: Happy Hare `main` at b7c0a35 (`extras/mmu/commands/mmu_calibration_commands.py`), AFC at 790e74d
//! (`extras/AFC_functions.py` `cmd_CALIBRATE_AFC`, `AFC_BoxTurtle.py`).

use super::actions::{
    ActionId, InputId, InputKey, StepAction, StepDetail, StepInput, StepInputs, StepNote, action, command_action,
};
use super::catalog::{Availability, HelperId, StepId, StepKind};
use super::extruder::{LENGTH_VALUE, ROTATION_DISTANCE_VALUE};
use super::results::{ResultKey, SetupResults, StepResult};
use crate::commands::{Command, SetupEffect};
use crate::sources::PrinterStatus;
use crate::sources::afc::{self, AfcStatus, LaneCalibration};
use crate::sources::happy_hare::{self, MmuStatus, UnitCalibration, commands as mmu};
use crate::sources::klipper::Setup;
use crate::sources::klipper::commands::parameter_value;
use serde_json::Value;

/// The names of the values the steps show; AFC's are the options it writes.
pub const BOWDEN_VALUE: &str = "bowden_length";
pub const ENCODER_VALUE: &str = "encoder_resolution";
pub const LANE_VALUE: &str = "dist_hub";
pub const HUB_BOWDEN_VALUE: &str = "afc_bowden_length";
pub const TD1_VALUE: &str = "td1_bowden_length";
/// The value before the last calibration, where the changer names it.
pub const BEFORE_VALUE: &str = "before";

/// Happy Hare takes `LENGTH=` only above 50 mm (`mmu_calibration_commands.py` L81) and moves 100 mm by default.
const MIN_MOVE_MM: f64 = 51.0;
const DEFAULT_MOVE_MM: f64 = 100.0;
/// Longer moves only cost filament (assumed; Happy Hare sets no limit).
const MAX_MOVE_MM: f64 = 500.0;
/// A measured length beyond twice the asked one is a typing error (assumed).
const MAX_MEASURED_FACTOR: f64 = 2.0;
const MIN_MEASURED_MM: f64 = 1.0;
const MIN_BOWDEN_MM: f64 = 1.0;
/// Step size of AFC's own TD-1 button (`AFC_unit.py` L469).
const TD1_STEP_MM: u32 = 50;

/// These commands end well although they refused or failed, and only write a `!!` line (`mmu_logger.py` L141-144,
/// `AFC_logger.py` L224-240).
const REPORT_ERRORS_AS_LINES: [&str; 7] = [
    mmu::TEST_MOVE,
    mmu::CALIBRATE_GEAR,
    mmu::CALIBRATE_ENCODER,
    mmu::CALIBRATE_GATE,
    mmu::CALIBRATE_BOWDEN,
    afc::CALIBRATE,
    afc::LANE_RESET,
];

/// Whether a `!!` line during `command` means that it failed.
pub fn reports_errors_as_lines(command: &str) -> bool {
    REPORT_ERRORS_AS_LINES.iter().any(|name| name.eq_ignore_ascii_case(command))
}

/// The gates or lanes to calibrate. A machine whose gates all share their values has one per unit.
pub(super) fn targets(status: &PrinterStatus) -> Vec<String> {
    if let Some(mmu) = status.happy_hare() {
        return mmu
            .calibration
            .iter()
            .flat_map(|unit| {
                let gates = if unit.gear_per_gate || unit.bowden_per_gate { unit.num_gates } else { 1 };
                (unit.first_gate..unit.first_gate + gates).map(|gate| gate.to_string())
            })
            .collect();
    }
    let lanes = status.afc.as_ref().map(|afc| afc.calibration.as_slice()).unwrap_or_default();
    lanes.iter().filter(|lane| !lane.unsupported).map(|lane| lane.lane.clone()).collect()
}

/// The steps in the order the projects' guides take them: a later one needs the values of the earlier ones.
pub(super) fn steps(setup: &Setup, status: &PrinterStatus) -> Vec<(StepId, StepKind)> {
    let present: Vec<(StepId, bool)> = if let Some(mmu) = status.happy_hare() {
        let any = |test: fn(&UnitCalibration) -> bool| mmu.calibration.iter().any(test);
        vec![
            (StepId::FilamentMove, setup.knows_command(mmu::CALIBRATE_GEAR)),
            (StepId::GearDistance, setup.knows_command(mmu::CALIBRATE_GEAR)),
            (
                StepId::EncoderResolution,
                any(UnitCalibration::has_encoder) && setup.knows_command(mmu::CALIBRATE_ENCODER),
            ),
            (StepId::OtherGates, any(has_other_gates) && setup.knows_command(mmu::CALIBRATE_GATE)),
            (StepId::BowdenLength, any(|unit| unit.has_bowden) && setup.knows_command(mmu::CALIBRATE_BOWDEN)),
        ]
    } else if let Some(afc) = status.afc.as_ref().filter(|_| setup.knows_command(afc::CALIBRATE)) {
        let any =
            |test: fn(&LaneCalibration) -> bool| afc.calibration.iter().any(|lane| !lane.unsupported && test(lane));
        vec![
            (StepId::LaneLength, any(|lane| !lane.direct)),
            (StepId::BowdenLength, any(|_| true)),
            (StepId::Td1Length, any(|lane| lane.has_td1)),
        ]
    } else {
        Vec::new()
    };
    present.into_iter().filter(|(_, present)| *present).map(|(step, _)| (step, StepKind::Command)).collect()
}

/// The encoder compares the other gates with the first one (`mmu_calibration_mixins.py` L300-322).
fn has_other_gates(unit: &UnitCalibration) -> bool {
    unit.has_encoder() && unit.gear_per_gate && unit.num_gates > 1
}

/// What a step works with.
struct Open<'a> {
    status: &'a PrinterStatus,
    step: StepId,
    target: &'a str,
    inputs: &'a StepInputs,
    results: &'a SetupResults,
}

impl Open<'_> {
    fn entered(&self, input: InputId) -> Option<f64> {
        let target = Some(self.target.to_owned());
        self.inputs.0.get(&InputKey { helper: HelperId::FilamentChanger, step: self.step, target, input }).copied()
    }

    fn result(&self, step: StepId) -> Option<&StepResult> {
        self.results.get(&key(step, self.target))
    }

    /// A script that moves only filament: locked while the print moves, open in a pause to save a print.
    fn script(&self, id: ActionId, script: String) -> StepAction {
        action(id, script, SetupEffect::Extrudes, false, self.status)
    }
}

fn key(step: StepId, target: &str) -> ResultKey {
    ResultKey { helper: HelperId::FilamentChanger, step, target: Some(target.to_owned()) }
}

pub(super) fn changer_detail(
    status: &PrinterStatus,
    step: StepId,
    target: &str,
    inputs: &StepInputs,
    results: &SetupResults,
    detail: &mut StepDetail,
) {
    let open = Open { status, step, target, inputs, results };
    if let Some(mmu) = status.happy_hare() {
        let gate = target.parse().ok();
        if let Some((gate, unit)) =
            gate.and_then(|gate| Some((gate, mmu.calibration.iter().find(|u| u.contains(gate))?)))
        {
            gate_detail(&open, mmu, unit, gate, detail);
        }
    } else if let Some(afc) = status.afc.as_ref()
        && let Some(lane) = afc.calibration.iter().find(|lane| lane.lane == target)
    {
        lane_detail(&open, afc, lane, detail);
    }
}

fn gate_detail(open: &Open, mmu: &MmuStatus, unit: &UnitCalibration, gate: usize, detail: &mut StepDetail) {
    let applies = match open.step {
        StepId::EncoderResolution => unit.has_encoder(),
        StepId::OtherGates => has_other_gates(unit),
        StepId::BowdenLength => unit.has_bowden,
        _ => true,
    };
    if !applies {
        detail.notes.push(StepNote::NotForThisUnit);
        return;
    }
    show_gate_value(open.step, unit, gate, detail);
    // Every command but `MMU_CALIBRATE_GATE GATE=` acts on the selected gate. A script that selects first would go on
    // after a refused selection and write the value to the wrong gate.
    if open.step != StepId::OtherGates && usize::try_from(mmu.gate) != Ok(gate) {
        detail.notes.push(StepNote::GateNotSelected);
        detail.actions.push(command_action(ActionId::SelectGate, Command::MmuSelectGate { gate }, false, open.status));
    } else {
        match open.step {
            StepId::FilamentMove => move_detail(open, mmu, detail),
            StepId::GearDistance => gear_detail(open, detail),
            StepId::EncoderResolution => {
                detail.actions.push(open.script(ActionId::MeasureEncoder, mmu::CALIBRATE_ENCODER.to_owned()));
                detail.notes.push(StepNote::EncoderNeedsFilament);
            }
            StepId::OtherGates => other_gates_detail(open, unit, gate, detail),
            StepId::BowdenLength => gate_bowden_detail(open, mmu, unit, detail),
            _ => {}
        }
    }
    if !mmu.enabled {
        detail.notes = vec![StepNote::ChangerDisabled];
        block_all(detail);
    }
}

fn show_gate_value(step: StepId, unit: &UnitCalibration, gate: usize, detail: &mut StepDetail) {
    let (name, value, decimals, per_gate) = match step {
        StepId::GearDistance | StepId::OtherGates => {
            (ROTATION_DISTANCE_VALUE, unit.gear_of(gate), 4, unit.gear_per_gate)
        }
        StepId::EncoderResolution => (ENCODER_VALUE, unit.encoder_of(gate), 4, true),
        StepId::BowdenLength => (BOWDEN_VALUE, unit.bowden_of(gate), 1, unit.bowden_per_gate),
        _ => return,
    };
    detail.computed.push(shown(name, value, decimals));
    if !per_gate && unit.num_gates > 1 {
        detail.notes.push(StepNote::CountsForUnit);
    }
}

fn move_detail(open: &Open, mmu: &MmuStatus, detail: &mut StepDetail) {
    let input = StepInput {
        id: InputId::FilamentLength,
        value: Some(open.entered(InputId::FilamentLength).unwrap_or(DEFAULT_MOVE_MM)),
        min: Some(MIN_MOVE_MM),
        max: Some(MAX_MOVE_MM),
    };
    // GRIP keeps the filament held for the measurement (`mmu_test_move.py` L46).
    let script = format!("{} MOVE={:.0} GRIP=1", mmu::TEST_MOVE, input.value.unwrap_or_default());
    detail.actions.push(with_input(open.script(ActionId::MoveFilament, script), &input));
    detail.inputs.push(input);
    // Happy Hare does not refuse it.
    detail.notes.push(if mmu.is_filament_loaded() { StepNote::MovePushesOn } else { StepNote::CutFilamentFlush });
}

/// Happy Hare multiplies the value in use by measured / asked: the same measurement counts once, so after setting it
/// the filament has to be moved again.
fn gear_detail(open: &Open, detail: &mut StepDetail) {
    let set = open.result(StepId::GearDistance);
    let moved = open.result(StepId::FilamentMove).filter(|moved| set.is_none_or(|set| moved.at > set.at));
    let Some(length) = moved.and_then(|moved| moved.number(LENGTH_VALUE)) else {
        detail.notes.push(StepNote::MoveFilamentFirst);
        return;
    };
    let input = StepInput {
        id: InputId::MeasuredLength,
        value: open.entered(InputId::MeasuredLength),
        min: Some(MIN_MEASURED_MM),
        max: Some(length * MAX_MEASURED_FACTOR),
    };
    detail.computed.push((LENGTH_VALUE.to_owned(), format!("{length:.1}")));
    let script = format!("{} LENGTH={length:.0} MEASURED={:.1}", mmu::CALIBRATE_GEAR, input.value.unwrap_or_default());
    detail.actions.push(with_input(open.script(ActionId::SetGear, script), &input));
    detail.inputs.push(input);
}

fn other_gates_detail(open: &Open, unit: &UnitCalibration, gate: usize, detail: &mut StepDetail) {
    if gate == unit.first_gate {
        detail.notes.push(StepNote::ReferenceGate);
    } else {
        let script = format!("{} GATE={gate}", mmu::CALIBRATE_GATE);
        detail.actions.push(open.script(ActionId::MeasureGate, script));
    }
    let script = format!("{} ALL=1 UNIT={}", mmu::CALIBRATE_GATE, parameter_value(&unit.unit));
    detail.actions.push(open.script(ActionId::MeasureGates, script));
}

fn gate_bowden_detail(open: &Open, mmu: &MmuStatus, unit: &UnitCalibration, detail: &mut StepDetail) {
    if unit.bowden_by_collision() {
        let input = StepInput {
            id: InputId::BowdenEstimate,
            value: open.entered(InputId::BowdenEstimate),
            min: Some(MIN_BOWDEN_MM),
            max: None,
        };
        let script = format!("{} BOWDEN_LENGTH={:.0}", mmu::CALIBRATE_BOWDEN, input.value.unwrap_or_default());
        detail.actions.push(with_input(open.script(ActionId::MeasureBowden, script), &input));
        detail.inputs.push(input);
        detail.notes.push(StepNote::BowdenEstimateBelow);
    } else if unit.has_extruder_sensor {
        detail.actions.push(open.script(ActionId::MeasureBowden, mmu::CALIBRATE_BOWDEN.to_owned()));
    }
    detail.actions.push(open.script(ActionId::BowdenByHand, format!("{} MANUAL=1", mmu::CALIBRATE_BOWDEN)));
    detail.notes.push(StepNote::BowdenByHandFirst);
    if mmu.is_filament_loaded() {
        detail.notes = vec![StepNote::ChangerLoaded];
        block_all(detail);
    }
}

fn lane_detail(open: &Open, afc: &AfcStatus, lane: &LaneCalibration, detail: &mut StepDetail) {
    let name = parameter_value(&lane.lane);
    let (value, action) = match open.step {
        StepId::LaneLength if !lane.direct => {
            let measure = open.script(ActionId::MeasureLane, format!("{} LANE={name}", afc::CALIBRATE));
            (Some((LANE_VALUE, lane.lane_length)), StepAction { confirm: lane.ejects, ..measure })
        }
        StepId::BowdenLength => {
            let value = if lane.direct { (LANE_VALUE, lane.lane_length) } else { (HUB_BOWDEN_VALUE, lane.hub_length) };
            if !lane.direct {
                detail.notes.push(StepNote::OneLanePerHub);
            }
            (Some(value), open.script(ActionId::MeasureBowden, format!("{} BOWDEN={name}", afc::CALIBRATE)))
        }
        StepId::Td1Length if lane.has_td1 => {
            detail.notes.push(StepNote::Td1TakesLong);
            let script = format!("{} TD1={name} DISTANCE={TD1_STEP_MM}", afc::CALIBRATE);
            (None, open.script(ActionId::MeasureTd1, script))
        }
        _ => {
            detail.notes.push(StepNote::NotForThisLane);
            return;
        }
    };
    if let Some((name, value)) = value {
        detail.computed.push(shown(name, value, 1));
    }
    detail.computed.extend(last_run_values(open, value.and_then(|(_, value)| value)));
    detail.actions.push(action);
    if let Some(refusal) = lane_refusal(open.step, afc, &lane.lane) {
        detail.notes = vec![refusal];
        block_all(detail);
    }
    let unit = afc.lane(&lane.lane).map(|lane| lane.unit.as_str()).unwrap_or_default();
    let in_unit = afc.lanes.iter().filter(|lane| lane.unit == unit).count();
    if open.step == StepId::LaneLength && in_unit > 1 {
        let script = format!("{} LANE=all UNIT={}", afc::CALIBRATE, parameter_value(unit));
        let mut all = StepAction { confirm: true, ..open.script(ActionId::MeasureLanes, script) };
        if afc.current_load.is_some() {
            block(&mut all);
        }
        detail.actions.push(all);
    }
}

/// What only the last run tells: the value before it, as long as its own one still counts, and the TD-1 length, which
/// AFC reports nowhere else.
fn last_run_values(open: &Open, current: Option<f64>) -> Vec<(String, String)> {
    /// The status and AFC's answer may round differently.
    const SAME_MM: f64 = 0.1;
    let Some(result) = open.result(open.step) else { return Vec::new() };
    if open.step == StepId::Td1Length {
        return result.values.clone();
    }
    let measured = result.values.first().and_then(|(_, value)| value.parse::<f64>().ok());
    let counts = measured.zip(current).is_some_and(|(measured, current)| (measured - current).abs() < SAME_MM);
    let before = result.values.iter().filter(|(name, _)| counts && name == BEFORE_VALUE);
    before.cloned().collect()
}

/// Why AFC would refuse the lane (`AFC_functions.py` L3042-3045, L1141-1144, `AFC_BoxTurtle.py` L559-567).
fn lane_refusal(step: StepId, afc: &AfcStatus, name: &str) -> Option<StepNote> {
    let lane = afc.lane(name)?;
    let hub_triggered = lane.hub.as_deref().and_then(|hub| afc.hub(hub)).and_then(|hub| hub.switch) == Some(true);
    if afc.current_load.is_some() {
        Some(StepNote::ChangerLoaded)
    } else if lane.load == Some(false) || lane.prep == Some(false) {
        Some(StepNote::LaneNotLoaded)
    } else if hub_triggered && step != StepId::BowdenLength {
        Some(StepNote::HubNotClear)
    } else {
        None
    }
}

/// AFC's offer to pull a lane back out of the hub after a failed calibration, with the distance it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubReset {
    pub lane: String,
    pub script: String,
}

/// The button for AFC's offer; `None` once the hub is clear or the toolhead loaded, where AFC refuses it
/// (`AFC_functions.py` `cmd_AFC_LANE_RESET`).
pub fn back_to_hub(reset: &HubReset, status: &PrinterStatus) -> Option<StepAction> {
    let afc = status.afc.as_ref()?;
    let hub = afc.hub(afc.lane(&reset.lane)?.hub.as_deref()?)?;
    (hub.switch != Some(false) && afc.current_load.is_none())
        .then(|| action(ActionId::BackToHub, reset.script.clone(), SetupEffect::Extrudes, false, status))
}

fn with_input(mut action: StepAction, input: &StepInput) -> StepAction {
    if !input.is_valid() && action.availability == Availability::Ready {
        action.availability = Availability::NeedsInput;
    }
    action
}

fn block(action: &mut StepAction) {
    if action.availability == Availability::Ready {
        action.availability = Availability::Blocked;
    }
}

fn block_all(detail: &mut StepDetail) {
    detail.actions.iter_mut().for_each(block);
}

/// A value as the step shows it; empty while it is not calibrated.
fn shown(name: &str, value: Option<f64>, decimals: usize) -> (String, String) {
    (name.to_owned(), value.map(|value| format!("{value:.decimals$}")).unwrap_or_default())
}

/// The result of a finished Happy Hare command, from the values it saved for the gate it ran on.
pub(super) fn gate_result(command: &str, script: &str, status: &Value, now: i64) -> Option<(ResultKey, StepResult)> {
    let gate = match parameter(script, "GATE") {
        Some(gate) => gate.parse().ok()?,
        None if parameter(script, "ALL").is_some() => return None,
        None => happy_hare::selected_gate(status)?,
    };
    let saved = || happy_hare::values_of_gate(status, gate);
    let (step, name, value) = match command {
        mmu::TEST_MOVE => (StepId::FilamentMove, LENGTH_VALUE, parameter(script, "MOVE")?.to_owned()),
        mmu::CALIBRATE_GEAR => (StepId::GearDistance, ROTATION_DISTANCE_VALUE, format!("{:.4}", saved()?.gear?)),
        mmu::CALIBRATE_GATE => (StepId::OtherGates, ROTATION_DISTANCE_VALUE, format!("{:.4}", saved()?.gear?)),
        mmu::CALIBRATE_ENCODER => (StepId::EncoderResolution, ENCODER_VALUE, format!("{:.4}", saved()?.encoder?)),
        mmu::CALIBRATE_BOWDEN => (StepId::BowdenLength, BOWDEN_VALUE, format!("{:.1}", saved()?.bowden?)),
        _ => return None,
    };
    let values = vec![(name.to_owned(), value)];
    Some((key(step, &gate.to_string()), StepResult { at: now, section: None, values }))
}

/// The result of `CALIBRATE_AFC` for one lane: `<option>: New: <mm> Old: <mm>` (`AFC_BoxTurtle.py` L324, L436, L627).
/// Without that line (units that measure otherwise, all lanes at once) the step shows AFC's answer.
pub(super) fn lane_result(script: &str, lines: &[&str], now: i64) -> Option<(ResultKey, StepResult)> {
    let (step, lane, options): (_, _, &[&str]) = if let Some(lane) = parameter(script, "TD1") {
        (StepId::Td1Length, lane, &[TD1_VALUE])
    } else if let Some(lane) = parameter(script, "BOWDEN") {
        (StepId::BowdenLength, lane, &[HUB_BOWDEN_VALUE, LANE_VALUE])
    } else {
        (StepId::LaneLength, parameter(script, "LANE").filter(|lane| *lane != "all")?, &[LANE_VALUE])
    };
    let (option, new, old) = options.iter().find_map(|option| {
        let (new, old) = lines.iter().find_map(|line| new_and_old(line, option))?;
        Some((option, new, old))
    })?;
    let values = vec![((*option).to_owned(), new.to_owned()), (BEFORE_VALUE.to_owned(), old.to_owned())];
    Some((key(step, lane), StepResult { at: now, section: None, values }))
}

fn new_and_old<'a>(line: &'a str, option: &str) -> Option<(&'a str, &'a str)> {
    let (before, rest) = line.split_once(": New: ")?;
    let (new, old) = rest.split_once(" Old: ")?;
    let new = new.trim();
    (before.split_whitespace().last() == Some(option) && new.parse::<f64>().is_ok()).then_some((new, old.trim()))
}

/// The value of `NAME=` in the first line of a script, without the quotes around a name with a space.
pub(crate) fn parameter<'a>(script: &'a str, name: &str) -> Option<&'a str> {
    let line = script.lines().next()?;
    line.match_indices('=').find_map(|(at, _)| {
        let named = line[..at].split_whitespace().last()?.eq_ignore_ascii_case(name);
        let rest = &line[at + 1..];
        let value = match rest.strip_prefix('"') {
            Some(quoted) => quoted.split('"').next(),
            None => rest.split_whitespace().next(),
        };
        named.then_some(value?)
    })
}

#[cfg(test)]
mod tests;
