//! What the helper Rotation distance shows and does: heat an extruder, then measure. Every gear is measured the same
//! way: mark the filament, extrude a length, enter what is left to the mark, as often as wanted
//! (`docs/Rotation_Distance.md` l.55-80).

use super::gear::{Gear, Turn, gears};
use super::measurements::{Correction, Measurement, correction, same_used, standing_out};
use crate::commands::{Command, SetupEffect};
use crate::domain::setup::actions::{
    ActionId, InputId, InputKey, StepAction, StepDetail, StepInput, StepInputs, StepNote, action, command_action,
};
use crate::domain::setup::catalog::{Availability, HelperId, StepId};
use crate::domain::setup::results::{ResultKey, SetupResults};
use crate::sources::PrinterStatus;
use crate::sources::happy_hare::{MmuStatus, commands as mmu};
use crate::sources::klipper::commands::{self as klipper, ROTATION_DISTANCE};
use crate::sources::klipper::{DEFAULT_MIN_EXTRUDE_TEMP, ExtruderConfig, Setup};

/// The name of the value the step keeps as its result.
pub const ROTATION_DISTANCE_VALUE: &str = "rotation_distance";
/// The speeds to choose from; slower is of no use (Frank, 2026-12-30).
pub const MEASURE_SPEEDS_MM_S: [f64; 4] = [1.0, 3.0, 5.0, 10.0];
/// Klipper's guide rounds the new value to three decimals (`docs/Rotation_Distance.md` l.72-75).
pub const ROTATION_DECIMALS: usize = 3;

/// The length offered first (Ellis' 100 mm), if the limit allows it.
const DEFAULT_LENGTH_MM: f64 = 100.0;
/// The mark lies this much further than the length, so that it stays visible after extruding.
const MARK_BEYOND_LENGTH_MM: f64 = 20.0;
const MIN_MARK_BEYOND_LENGTH_MM: f64 = 1.0;
/// A mark further away is a typing error (assumed).
const MAX_MARK_MM: f64 = 1000.0;
/// Off by more than this, measure again with the new value (`docs/Rotation_Distance.md` l.76-80).
const MEASURE_AGAIN_ABOVE_MM: f64 = 2.0;

/// The rotation distance of a gear and what to make of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RotationChange {
    /// In use, or configured while nothing was measured; `None` for a gate that is not calibrated.
    pub used: Option<f64>,
    /// What the measurements give, or what was set last and is not in the configuration.
    pub new: Option<f64>,
    /// The config section to enter the value in by hand; `None` where it can be saved.
    pub section: Option<String>,
}

/// Whether `step` is there for `target`: only an extruder is heated.
pub fn step_applies(setup: &Setup, step: StepId, target: &str) -> bool {
    step != StepId::Heat || extruder(setup, target).is_some()
}

fn extruder<'a>(setup: &'a Setup, target: &str) -> Option<&'a ExtruderConfig> {
    setup.extruders.iter().find(|extruder| extruder.name == target)
}

pub(in crate::domain::setup) fn result_key(target: &str) -> ResultKey {
    ResultKey { helper: HelperId::RotationDistance, step: StepId::Measure, target: Some(target.to_owned()) }
}

pub(in crate::domain::setup) fn rotation_detail(
    setup: &Setup,
    status: &PrinterStatus,
    step: StepId,
    target: &str,
    inputs: &StepInputs,
    results: &SetupResults,
    detail: &mut StepDetail,
) {
    match step {
        StepId::Heat if extruder(setup, target).is_some() => heat_detail(status, target, inputs, detail),
        StepId::Measure => {
            if let Some((_, gear)) = gears(setup, status).into_iter().find(|(name, _)| name == target) {
                let turn = Turn::of(&gear, setup, status);
                Open { status, target, gear, turn, inputs, results }.show(detail);
            }
        }
        _ => {}
    }
}

fn entered(inputs: &StepInputs, step: StepId, target: &str, input: InputId) -> Option<f64> {
    let key = InputKey { helper: HelperId::RotationDistance, step, target: Some(target.to_owned()), input };
    inputs.numbers.get(&key).copied()
}

fn heat_detail(status: &PrinterStatus, heater: &str, inputs: &StepInputs, detail: &mut StepDetail) {
    let limits = status.heaters.iter().find(|candidate| candidate.object == heater);
    let input = StepInput {
        id: InputId::ExtrudeTemperature,
        value: entered(inputs, StepId::Heat, heater, InputId::ExtrudeTemperature),
        min: Some(limits.and_then(|heater| heater.min_extrude_temp).unwrap_or(DEFAULT_MIN_EXTRUDE_TEMP)),
        max: limits.and_then(|heater| heater.max_temp),
    };
    let set = |id, target| action(id, klipper::heater_target(heater, target), SetupEffect::Heats, false, status);
    detail.actions.push(ready_if(input.is_valid(), set(ActionId::Heat, input.value.unwrap_or_default())));
    detail.actions.push(set(ActionId::HeatOff, 0.0));
    detail.inputs.push(input);
}

/// The open step Measure of one gear.
struct Open<'a> {
    status: &'a PrinterStatus,
    target: &'a str,
    gear: Gear,
    turn: Turn,
    inputs: &'a StepInputs,
    results: &'a SetupResults,
}

impl Open<'_> {
    fn show(&self, detail: &mut StepDetail) {
        let rows = self.rows();
        detail.standing_out = standing_out(&rows);
        let measured = correction(&rows);
        detail.rotation = Some(self.change(&rows, measured.as_ref()));
        detail.measurements = rows;

        let (length, mark) = self.lengths();
        detail.speed = self.speed();
        let extrude = self.extrude(&length, &mark);
        detail.notes.extend(self.length_note(&length, &mark));
        detail.inputs.extend([mark, length]);
        detail.actions.push(extrude);
        detail.actions.extend(self.take(measured.as_ref()));
        self.add_notes(measured.as_ref(), detail);
        self.refuse(detail);
    }

    /// The rows that count. Happy Hare corrects the value a gate has now, so rows of another one, saved elsewhere since,
    /// would correct it by an error it no longer has.
    fn rows(&self) -> Vec<Measurement> {
        let rows = self.inputs.measurements.of(self.target).iter();
        match self.gear {
            Gear::Gate { used, .. } => rows.filter(|row| same_used(row.used, used)).copied().collect(),
            Gear::Extruder(_) | Gear::Lane(_) => rows.copied().collect(),
        }
    }

    fn lengths(&self) -> (StepInput, StepInput) {
        let of = |input| entered(self.inputs, StepId::Measure, self.target, input);
        let (min, max) = self.turn.length_range(&self.gear, self.status);
        let length = of(InputId::ExtrudeLength).unwrap_or(DEFAULT_LENGTH_MM.min(max));
        let mark = of(InputId::MarkAt).unwrap_or(length + MARK_BEYOND_LENGTH_MM);
        let input = |id, value, min, max| StepInput { id, value: Some(value), min: Some(min), max: Some(max) };
        (
            input(InputId::ExtrudeLength, length, min, max),
            input(InputId::MarkAt, mark, length + MIN_MARK_BEYOND_LENGTH_MM, MAX_MARK_MM),
        )
    }

    /// Why the entered lengths cannot be extruded.
    fn length_note(&self, length: &StepInput, mark: &StepInput) -> Option<StepNote> {
        if !length.is_valid() {
            let limited = length.value > length.max && matches!(self.turn, Turn::Toolhead | Turn::TooCold);
            return Some(if limited { StepNote::LengthOverLimit } else { StepNote::LengthOutOfRange });
        }
        if mark.value < mark.min {
            return Some(StepNote::MarkWithinLength);
        }
        (mark.value > mark.max).then_some(StepNote::MarkTooFar)
    }

    fn speed(&self) -> Option<f64> {
        let first = self.turn.first_speed()?;
        Some(self.inputs.measure_speed.filter(|speed| MEASURE_SPEEDS_MM_S.contains(speed)).unwrap_or(first))
    }

    fn extrude(&self, length: &StepInput, mark: &StepInput) -> StepAction {
        let id = if self.turn.asks_first() { ActionId::ExtrudeCold } else { ActionId::Extrude };
        let script = self.turn.script(&self.gear, length.value.unwrap_or_default(), self.speed().unwrap_or_default());
        let extrude = action(id, script, SetupEffect::Extrudes, self.turn.asks_first(), self.status);
        ready_if(length.is_valid() && mark.is_valid(), extrude)
    }

    /// The button that takes the value: saves it at a gate, sets it until the restart at an extruder. AFC can do
    /// neither: it goes back to the configured value whenever its buffer corrects (`AFC_stepper.py` L392-399).
    fn take(&self, measured: Option<&Correction>) -> Option<StepAction> {
        match &self.gear {
            // Happy Hare multiplies the value in use by measured / length itself (`mmu_calibration_commands.py` L98).
            Gear::Gate { .. } => {
                let (length, extruded) = measured.map_or_default(|measured| (measured.length, measured.extruded));
                let script = format!("{} LENGTH={length:.2} MEASURED={extruded:.2}", mmu::CALIBRATE_GEAR);
                let save = action(ActionId::SaveRotation, script, SetupEffect::Extrudes, false, self.status);
                Some(ready_if(measured.is_some(), save))
            }
            Gear::Extruder(extruder) => {
                let new = measured.and_then(|measured| measured.new);
                let again = self.set_before(extruder).filter(|_| self.rows().is_empty());
                let id = if again.is_some() { ActionId::SetRotationAgain } else { ActionId::SetRotation };
                let value = new.or(again);
                let script = format!(
                    "{ROTATION_DISTANCE} EXTRUDER={} DISTANCE={:.ROTATION_DECIMALS$}",
                    extruder.name,
                    value.unwrap_or_default()
                );
                // A new value would change the rest of a paused print.
                Some(ready_if(value.is_some(), action(id, script, SetupEffect::Heats, false, self.status)))
            }
            Gear::Lane(_) => None,
        }
    }

    /// The value set last, unless the configuration has it by now.
    fn set_before(&self, extruder: &ExtruderConfig) -> Option<f64> {
        let set = self.results.get(&result_key(self.target))?.number(ROTATION_DISTANCE_VALUE)?;
        (shown(set) != shown(extruder.rotation_distance)).then_some(set)
    }

    fn change(&self, rows: &[Measurement], measured: Option<&Correction>) -> RotationChange {
        let in_use = rows.last().map(|row| row.used);
        let new = measured.and_then(|measured| measured.new);
        match &self.gear {
            Gear::Extruder(extruder) => RotationChange {
                used: in_use.unwrap_or(Some(extruder.rotation_distance)),
                new: if rows.is_empty() { self.set_before(extruder) } else { new },
                section: Some(extruder.name.clone()),
            },
            Gear::Gate { used, .. } => RotationChange { used: in_use.unwrap_or(*used), new, section: None },
            Gear::Lane(drive) => RotationChange {
                used: in_use.unwrap_or(Some(drive.rotation_distance)),
                new,
                section: Some(drive.section.clone()),
            },
        }
    }

    fn add_notes(&self, measured: Option<&Correction>, detail: &mut StepDetail) {
        let notes = &mut detail.notes;
        if self.is_loaded() {
            notes.push(StepNote::MovePushesOn);
        }
        if detail.measurements.is_empty() && detail.actions[0].availability != Availability::NeedsInput {
            notes.push(StepNote::MarkFilament);
        }
        if self.turn == Turn::Toolhead && self.status.motion.extrude_factor != 1.0 {
            notes.push(StepNote::FlowFactorNotNormal);
        }
        if detail.rotation.as_ref().is_some_and(|rotation| rotation.new.is_some()) {
            match self.gear {
                Gear::Extruder(_) => notes.push(StepNote::RotationNotSaved),
                Gear::Lane(_) => notes.push(StepNote::RotationIntoConfig),
                Gear::Gate { .. } => {}
            }
        }
        if !detail.standing_out.is_empty() {
            notes.push(StepNote::EncoderStandsOut);
        } else if measured.is_some_and(|measured| (measured.extruded - measured.length).abs() > MEASURE_AGAIN_ABOVE_MM)
        {
            notes.push(StepNote::RotationMeasureAgain);
        }
        if let (Gear::Gate { gate, .. }, Some(mmu)) = (&self.gear, self.status.happy_hare()) {
            self.add_gate_notes(*gate, mmu, notes);
        }
    }

    /// Whether the filament of this gate or lane reaches into the toolhead.
    fn is_loaded(&self) -> bool {
        match &self.gear {
            Gear::Extruder(_) => false,
            Gear::Gate { gate, .. } => self
                .status
                .happy_hare()
                .is_some_and(|mmu| usize::try_from(mmu.gate) == Ok(*gate) && mmu.is_filament_loaded()),
            Gear::Lane(drive) => {
                self.status.afc.as_ref().is_some_and(|afc| afc.current_load.as_ref() == Some(&drive.lane))
            }
        }
    }

    fn add_gate_notes(&self, gate: usize, mmu: &MmuStatus, notes: &mut Vec<StepNote>) {
        let Some(unit) = mmu.calibration.iter().find(|unit| unit.contains(gate)) else { return };
        if !unit.gear_per_gate && unit.num_gates > 1 {
            notes.push(StepNote::CountsForUnit);
        }
        // The encoder's resolution was measured against the gear's old value (`mmu_calibration_mixins.py` L254).
        let saved = self.results.get(&result_key(self.target)).map(|result| result.at);
        let encoder = (unit.first_gate..unit.first_gate + unit.num_gates)
            .filter_map(|gate| {
                let target = Some(gate.to_string());
                let step = StepId::EncoderResolution;
                self.results.get(&ResultKey { helper: HelperId::FilamentChanger, step, target })
            })
            .map(|result| result.at)
            .max();
        if unit.has_encoder() && self.rows().is_empty() && saved.is_some() && saved > encoder {
            notes.push(StepNote::CalibrateEncoderNext);
        }
    }

    /// What rules the measurement out right now, in place of the other notes.
    fn refuse(&self, detail: &mut StepDetail) {
        let refusal = match &self.gear {
            Gear::Extruder(extruder) if self.status.extruder.active_name() != extruder.name => {
                Some(StepNote::ExtruderNotActive)
            }
            Gear::Extruder(_) if self.turn == Turn::TooCold => {
                // The value can still be set; only extruding needs the heat.
                block(&mut detail.actions[..1]);
                detail.notes.insert(0, StepNote::ColdNeedsHeat);
                None
            }
            Gear::Gate { gate, .. } => self.status.happy_hare().and_then(|mmu| {
                if !mmu.enabled {
                    return Some(StepNote::ChangerDisabled);
                }
                (usize::try_from(mmu.gate) != Ok(*gate)).then(|| {
                    // Both commands act on the selected gate. A script that selects first would go on after a refused
                    // selection and write the value to the wrong gate.
                    let select = Command::MmuSelectGate { gate: *gate };
                    detail.actions = vec![command_action(ActionId::SelectGate, select, false, self.status)];
                    StepNote::GateNotSelected
                })
            }),
            _ => None,
        };
        if let Some(refusal) = refusal {
            detail.notes = vec![refusal];
            if refusal != StepNote::GateNotSelected {
                block(&mut detail.actions);
            }
        }
        if let Some(underway) = &self.inputs.underway {
            block(&mut detail.actions);
            if underway.target != self.target {
                detail.notes = vec![StepNote::OtherGearRuns];
            }
        }
    }
}

fn block(actions: &mut [StepAction]) {
    for action in actions.iter_mut().filter(|action| action.availability == Availability::Ready) {
        action.availability = Availability::Blocked;
    }
}

fn ready_if(entered: bool, mut action: StepAction) -> StepAction {
    if !entered && action.availability == Availability::Ready {
        action.availability = Availability::NeedsInput;
    }
    action
}

fn shown(value: f64) -> String {
    format!("{value:.ROTATION_DECIMALS$}")
}
