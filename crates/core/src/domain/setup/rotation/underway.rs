//! A script of the step Measure from sending it to the end of its run. Meanwhile no gear is turned and no value taken:
//! a second one would wait in Klipper's queue, unseen, and a second tap would move or correct twice.

use super::measurements::Measurement;
use super::run::{MeasuredRun, measured_run};
use crate::commands::Command;
use crate::domain::macro_runs::{MacroRun, RunOutcome};
use crate::domain::setup::actions::{ActionId, InputId, StepAction, StepDetail, StepInputs};
use crate::sources::PrinterStatus;

#[derive(Clone, Debug, PartialEq)]
pub struct Underway {
    /// The gear, as [`gears`](super::gears) names it.
    pub target: String,
    script: String,
    task: Task,
}

#[derive(Clone, Debug, PartialEq)]
enum Task {
    /// An extrusion with the filament marked at `mark`, and where the changer's encoder stood.
    Measure {
        mark: f64,
        encoder: Option<f64>,
    },
    /// Happy Hare corrects the value in use by the measurements.
    Save,
    Set,
}

impl Task {
    fn of(action: ActionId, detail: &StepDetail, status: &PrinterStatus) -> Option<Self> {
        match action {
            ActionId::Extrude | ActionId::ExtrudeCold => {
                let mark = detail.inputs.iter().find(|input| input.id == InputId::MarkAt)?.value?;
                let encoder = status.happy_hare().and_then(|mmu| mmu.encoder_position);
                Some(Self::Measure { mark, encoder })
            }
            ActionId::SaveRotation => Some(Self::Save),
            ActionId::SetRotation | ActionId::SetRotationAgain => Some(Self::Set),
            _ => None,
        }
    }
}

impl StepInputs {
    /// The command of `action` at the gear `target` is about to be sent.
    pub fn rotation_sent(&mut self, action: &StepAction, detail: &StepDetail, target: &str, status: &PrinterStatus) {
        let Command::SetupScript { script, .. } = &action.command else { return };
        if let Some(task) = Task::of(action.id, detail, status) {
            self.underway = Some(Underway { target: target.to_owned(), script: script.clone(), task });
        }
    }

    /// A run has ended: one sent from here frees the gears, and an extrusion gives its row. Whether it was one.
    pub fn rotation_run_ended(&mut self, run: &MacroRun) -> bool {
        let Some(underway) = self.underway.take_if(|underway| underway.script == run.script) else { return false };
        match underway.task {
            Task::Measure { mark, encoder } => {
                if let Some(measured) = measured_run(run).filter(|measured| measured.target == underway.target) {
                    self.measurements.add(&underway.target, row(&measured, mark, encoder));
                }
            }
            // Done even if the status with the new value could not be read: the rows must not correct it once more.
            Task::Save if run.outcome == RunOutcome::Done => self.measurements.clear(&underway.target),
            Task::Save => self.drop_unknown_used(&underway.target),
            Task::Set => {}
        }
        true
    }

    /// A command was not carried out. Whether it was one of this step.
    pub fn rotation_refused(&mut self, command: &Command) -> bool {
        let refused = |underway: &mut Underway| matches!(command, Command::SetupScript { script, .. } if *script == underway.script);
        self.underway.take_if(refused).is_some()
    }

    /// The printer is gone or restarted: no answer comes any more.
    pub fn rotation_cut_off(&mut self) {
        if let Some(Underway { target, task: Task::Save, .. }) = self.underway.take() {
            self.drop_unknown_used(&target);
        }
    }

    /// A save that failed may still have been carried out, if only its answer got lost. Rows with a value in use show
    /// that by the new value of the gate; rows of a gate without one could not.
    fn drop_unknown_used(&mut self, target: &str) {
        if self.measurements.of(target).iter().any(|row| row.used.is_none()) {
            self.measurements.clear(target);
        }
    }
}

fn row(run: &MeasuredRun, mark: f64, encoder_before: Option<f64>) -> Measurement {
    // An encoder that did not move is switched off or absent.
    let encoder = encoder_before.zip(run.encoder_after).map(|(before, after)| after - before).filter(|mm| *mm > 0.0);
    Measurement { used: run.used, mark, length: run.length, encoder, ..Measurement::default() }
}
