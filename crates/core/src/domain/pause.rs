//! What the print page tells about a pause or an error, and whether a pause can be planned at a layer.
//!
//! Only sources that state something are used; the reason of a pause is never guessed. A pause started on this
//! display, in Mainsail, by a macro or by the file all read the same.

use crate::sources::happy_hare::PauseTimers;
use crate::sources::klipper::PrintState;
use crate::sources::mainsail_config::PlannedLayerPause;
use crate::sources::{PrinterStatus, Sources};

/// Something a source states while the print is paused or failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InterruptionFact {
    /// `print_stats.message`, set by Klipper, for example the error that stopped the print.
    KlipperMessage(String),
    /// Happy Hare's `reason_for_pause`.
    MmuReason(String),
    /// A line of Happy Hare's pause dialog that its status does not hold, usually from `MMU_ERROR_DIALOG MSG=`; the
    /// dialog itself is left out ([`crate::domain::covered_prompts`]).
    MmuNotice(String),
    /// Happy Hare's `pause_hint` (4.2 and newer): what to do about the pause.
    MmuHint(String),
    /// An enabled filament sensor sees no filament. A fact, not necessarily the cause of the pause.
    SensorEmpty { label: String },
    /// The active nozzle is below its `min_extrude_temp`, so Klipper refuses to extrude and Mainsail's RESUME macro
    /// aborts. Mirrors `can_extrude` (heater temperature >= `min_extrude_temp`, klippy/extras/heaters.py), read for
    /// the active extruder, with the degrees to show. Whole degrees, rounded.
    NozzleCold {
        /// The Klipper object name of the active extruder, for example `extruder1`.
        heater: String,
        temperature: i32,
        target: i32,
        min_extrude: i32,
    },
}

/// A paused or failed print and what is known about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interruption {
    /// The print stopped with an error; otherwise it is paused.
    pub failed: bool,
    pub facts: Vec<InterruptionFact>,
}

/// The pause or error of the print with every fact a source states; `None` while the print is not interrupted.
/// Happy Hare watches its own sensors and reports the reason itself, so the sensor facts only count without it.
pub fn interruption(status: &PrinterStatus) -> Option<Interruption> {
    interruption_with_notice(status, &[])
}

/// [`interruption`] with the lines a hidden Happy Hare dialog carries (`Coverage::Hide`), placed between the reason
/// and the hint as the dialog has them.
pub fn interruption_with_notice(status: &PrinterStatus, notice: &[String]) -> Option<Interruption> {
    let failed = match status.job.state {
        PrintState::Paused => false,
        PrintState::Error => true,
        _ => return None,
    };
    let mut facts = Vec::new();
    if let Some(message) = non_empty(&status.job.message) {
        facts.push(InterruptionFact::KlipperMessage(message));
    }
    match status.happy_hare() {
        Some(mmu) => {
            facts.extend(non_empty(&mmu.reason_for_pause).map(InterruptionFact::MmuReason));
            facts.extend(notice.iter().filter_map(|line| non_empty(line)).map(InterruptionFact::MmuNotice));
            facts.extend(non_empty(&mmu.pause_hint).map(InterruptionFact::MmuHint));
        }
        None => facts.extend(
            status
                .filament_sensors
                .iter()
                .filter(|sensor| sensor.reports_runout())
                .map(|sensor| InterruptionFact::SensorEmpty { label: sensor.label.clone() }),
        ),
    }
    let mut facts = without_repeats(facts);
    if !failed {
        facts.extend(cold_nozzle(status));
    }
    Some(Interruption { failed, facts })
}

/// What runs out while Happy Hare holds the paused print: the heater of the paused extruder and the idle timeout.
/// None of them outside a pause or without Happy Hare in charge.
pub fn pause_timers(status: &PrinterStatus) -> PauseTimers {
    match status.happy_hare() {
        Some(mmu) if status.job.state == PrintState::Paused => mmu.pause_timers,
        _ => PauseTimers::default(),
    }
}

/// The active nozzle is too cold to extrude; `None` while it is warm enough or its minimum is not known.
fn cold_nozzle(status: &PrinterStatus) -> Option<InterruptionFact> {
    let heater = status.heater(status.extruder.active_name())?;
    let min_extrude = heater.min_extrude_temp.filter(|minimum| *minimum > 0.0)?;
    (heater.temperature < min_extrude).then(|| InterruptionFact::NozzleCold {
        heater: heater.object.clone(),
        temperature: heater.temperature.round() as i32,
        target: heater.target.round() as i32,
        min_extrude: min_extrude.round() as i32,
    })
}

/// Happy Hare may hand its reason to Klipper as well; a text stated twice is shown once, at its first place.
fn without_repeats(facts: Vec<InterruptionFact>) -> Vec<InterruptionFact> {
    let mut kept: Vec<InterruptionFact> = Vec::with_capacity(facts.len());
    for fact in facts {
        let repeated = fact.text().is_some_and(|text| kept.iter().any(|seen| seen.text() == Some(text)));
        if !repeated {
            kept.push(fact);
        }
    }
    kept
}

impl InterruptionFact {
    /// The text a source stated; `None` for facts built from a reading.
    fn text(&self) -> Option<&str> {
        match self {
            Self::KlipperMessage(text) | Self::MmuReason(text) | Self::MmuNotice(text) | Self::MmuHint(text) => {
                Some(text)
            }
            Self::SensorEmpty { .. } | Self::NozzleCold { .. } => None,
        }
    }
}

fn non_empty(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Ways to plan a pause at a layer for the running print.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerPauseOffer {
    pub next_layer: bool,
    pub at_layer: bool,
    pub current_layer: u32,
    /// Known only if the slicer reports it (`SET_PRINT_STATS_INFO TOTAL_LAYER=`).
    pub total_layers: Option<u32>,
    /// What the macros have planned; `None` if their variables do not tell.
    pub plan: Option<PlannedLayerPause>,
}

/// A pause at a layer can be planned while a job runs, the slicer reports the layers (the macros act on that
/// report) and at least one of Mainsail's macros exists.
pub fn layer_pause_offer(sources: &Sources, status: &PrinterStatus) -> Option<LayerPauseOffer> {
    if !status.job.state.is_active() {
        return None;
    }
    let current_layer = status.job.current_layer?;
    let macros = sources.layer_pause?;
    Some(LayerPauseOffer {
        next_layer: macros.next_layer,
        at_layer: macros.at_layer,
        current_layer,
        total_layers: status.job.total_layer,
        plan: status.layer_pause_plan,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::happy_hare::MmuStatus;
    use crate::sources::klipper::{FilamentSensor, Heater, PrintJob};
    use crate::sources::mainsail_config::LayerPauseMacros;

    fn status(state: PrintState) -> PrinterStatus {
        PrinterStatus { job: PrintJob { state, ..PrintJob::default() }, ..PrinterStatus::default() }
    }

    fn sensor(label: &str, detected: bool) -> FilamentSensor {
        FilamentSensor {
            object: format!("filament_switch_sensor {label}"),
            label: label.into(),
            enabled: true,
            detected,
            ..FilamentSensor::default()
        }
    }

    #[test]
    fn a_pause_without_a_stated_reason_is_just_paused() {
        let interruption = interruption(&status(PrintState::Paused)).unwrap();

        assert!(!interruption.failed);
        assert!(interruption.facts.is_empty());
    }

    #[test]
    fn printing_and_finished_prints_are_not_interrupted() {
        for state in [PrintState::Standby, PrintState::Printing, PrintState::Complete, PrintState::Cancelled] {
            assert_eq!(interruption(&status(state)), None);
        }
    }

    #[test]
    fn an_error_carries_klippers_message() {
        let mut status = status(PrintState::Error);
        status.job.message = "Move out of range: 310.000 0.000 1.000 [12.000]\n".into();

        let interruption = interruption(&status).unwrap();

        assert!(interruption.failed);
        assert_eq!(
            interruption.facts,
            [InterruptionFact::KlipperMessage("Move out of range: 310.000 0.000 1.000 [12.000]".into())]
        );
    }

    #[test]
    fn empty_enabled_sensors_are_facts_without_mmu() {
        let mut status = status(PrintState::Paused);
        let mut disabled = sensor("Spare", false);
        disabled.enabled = false;
        status.filament_sensors = vec![sensor("Runout", false), sensor("Toolhead", true), disabled];

        let facts = interruption(&status).unwrap().facts;

        assert_eq!(facts, [InterruptionFact::SensorEmpty { label: "Runout".into() }]);
    }

    fn happy_hare(enabled: bool) -> MmuStatus {
        MmuStatus {
            version: "4.1.0".into(),
            enabled,
            reason_for_pause: "Runout at gate 1".into(),
            ..MmuStatus::default()
        }
    }

    #[test]
    fn the_pause_timers_count_only_while_happy_hare_holds_a_paused_print() {
        use crate::sources::reactor_time::{Deadline, ReactorClock};
        let clock = Some(ReactorClock::new(5000.0, std::time::Instant::now()));
        let timers = PauseTimers { heater_off: Deadline::convert(5600.0, clock), idle_timeout: None };
        let with_timers = |state: PrintState, enabled: bool| {
            let mut status = status(state);
            status.mmu = Some(MmuStatus { pause_timers: timers, ..happy_hare(enabled) });
            pause_timers(&status)
        };

        assert_eq!(with_timers(PrintState::Paused, true), timers);
        assert_eq!(with_timers(PrintState::Printing, true), PauseTimers::default());
        assert_eq!(with_timers(PrintState::Paused, false), PauseTimers::default());
        assert_eq!(pause_timers(&status(PrintState::Paused)), PauseTimers::default());
    }

    #[test]
    fn with_mmu_happy_hare_states_the_reason_and_the_sensors_are_left_out() {
        let mut status = status(PrintState::Paused);
        status.filament_sensors = vec![sensor("Toolhead", false)];
        status.mmu = Some(happy_hare(true));

        let facts = interruption(&status).unwrap().facts;

        assert_eq!(facts, [InterruptionFact::MmuReason("Runout at gate 1".into())]);
    }

    #[test]
    fn notice_lines_stand_between_reason_and_hint() {
        let mut status = status(PrintState::Paused);
        let mut mmu = happy_hare(true);
        mmu.pause_hint = "Reload gate 1".into();
        status.mmu = Some(mmu);

        let facts = interruption_with_notice(&status, &["Check the spool holder".into(), " ".into()]).unwrap().facts;

        assert_eq!(
            facts,
            [
                InterruptionFact::MmuReason("Runout at gate 1".into()),
                InterruptionFact::MmuNotice("Check the spool holder".into()),
                InterruptionFact::MmuHint("Reload gate 1".into()),
            ]
        );
    }

    #[test]
    fn notice_lines_need_happy_hare() {
        let facts = interruption_with_notice(&status(PrintState::Paused), &["Check".into()]).unwrap().facts;

        assert!(facts.is_empty());
    }

    #[test]
    fn the_pause_hint_follows_the_reason_and_is_optional() {
        let mut status = status(PrintState::Paused);
        let mut mmu = happy_hare(true);
        mmu.pause_hint = "Check the nozzle, then RESUME".into();
        status.mmu = Some(mmu);

        let facts = interruption(&status).unwrap().facts;

        assert_eq!(
            facts,
            [
                InterruptionFact::MmuReason("Runout at gate 1".into()),
                InterruptionFact::MmuHint("Check the nozzle, then RESUME".into())
            ]
        );
    }

    #[test]
    fn a_text_stated_by_klipper_and_happy_hare_is_shown_once() {
        let mut status = status(PrintState::Paused);
        status.job.message = " Runout at gate 1 ".into();
        status.mmu = Some(happy_hare(true));

        let facts = interruption(&status).unwrap().facts;

        assert_eq!(facts, [InterruptionFact::KlipperMessage("Runout at gate 1".into())]);
    }

    #[test]
    fn a_disabled_happy_hare_counts_as_none() {
        let mut status = status(PrintState::Paused);
        status.filament_sensors = vec![sensor("Toolhead", false)];
        status.mmu = Some(happy_hare(false));

        let facts = interruption(&status).unwrap().facts;

        assert_eq!(facts, [InterruptionFact::SensorEmpty { label: "Toolhead".into() }]);
    }

    fn nozzle(object: &str, temperature: f64, min_extrude: Option<f64>) -> Heater {
        Heater {
            object: object.into(),
            label: object.into(),
            temperature,
            min_extrude_temp: min_extrude,
            ..Heater::default()
        }
    }

    fn cold_fact(heater: &str, temperature: i32) -> InterruptionFact {
        InterruptionFact::NozzleCold { heater: heater.into(), temperature, target: 0, min_extrude: 170 }
    }

    #[test]
    fn a_cold_active_nozzle_is_a_fact_of_a_pause() {
        let mut status = status(PrintState::Paused);
        status.heaters = vec![nozzle("extruder", 48.4, Some(170.0))];

        assert_eq!(interruption(&status).unwrap().facts, [cold_fact("extruder", 48)]);
    }

    #[test]
    fn a_cold_nozzle_follows_the_other_facts() {
        let mut status = status(PrintState::Paused);
        status.mmu = Some(happy_hare(true));
        status.heaters = vec![nozzle("extruder", 48.0, Some(170.0))];

        let facts = interruption(&status).unwrap().facts;

        assert_eq!(facts, [InterruptionFact::MmuReason("Runout at gate 1".into()), cold_fact("extruder", 48)]);
    }

    #[test]
    fn a_warm_nozzle_or_an_unknown_minimum_is_no_fact() {
        let mut status = status(PrintState::Paused);
        status.heaters = vec![nozzle("extruder", 170.0, Some(170.0))];
        assert!(interruption(&status).unwrap().facts.is_empty());

        status.heaters = vec![nozzle("extruder", 20.0, None)];
        assert!(interruption(&status).unwrap().facts.is_empty());
    }

    #[test]
    fn an_error_does_not_state_a_cold_nozzle() {
        let mut status = status(PrintState::Error);
        status.heaters = vec![nozzle("extruder", 48.0, Some(170.0))];

        assert!(interruption(&status).unwrap().facts.is_empty());
    }

    #[test]
    fn only_the_active_extruder_counts() {
        let mut status = status(PrintState::Paused);
        status.extruder.active = Some("extruder1".into());
        status.heaters = vec![nozzle("extruder", 210.0, Some(170.0)), nozzle("extruder1", 48.0, Some(170.0))];

        assert_eq!(interruption(&status).unwrap().facts, [cold_fact("extruder1", 48)]);
    }

    fn sources(next_layer: bool, at_layer: bool) -> Sources {
        let layer_pause = (next_layer || at_layer).then_some(LayerPauseMacros { next_layer, at_layer });
        Sources { layer_pause, ..Sources::default() }
    }

    fn printing_at_layer(layer: Option<u32>) -> PrinterStatus {
        let mut status = status(PrintState::Printing);
        status.job.current_layer = layer;
        status.job.total_layer = Some(200);
        status.layer_pause_plan = Some(PlannedLayerPause { next_layer: false, at_layer: Some(50) });
        status
    }

    #[test]
    fn a_layer_pause_needs_a_macro_a_running_job_and_reported_layers() {
        let both = sources(true, true);

        assert_eq!(
            layer_pause_offer(&both, &printing_at_layer(Some(12))),
            Some(LayerPauseOffer {
                next_layer: true,
                at_layer: true,
                current_layer: 12,
                total_layers: Some(200),
                plan: Some(PlannedLayerPause { next_layer: false, at_layer: Some(50) }),
            })
        );
        assert_eq!(layer_pause_offer(&sources(false, false), &printing_at_layer(Some(12))), None);
        assert_eq!(layer_pause_offer(&both, &printing_at_layer(None)), None);
        assert_eq!(layer_pause_offer(&both, &status(PrintState::Complete)), None);
    }

    #[test]
    fn each_macro_is_offered_on_its_own() {
        let offer = layer_pause_offer(&sources(false, true), &printing_at_layer(Some(3))).unwrap();

        assert!(!offer.next_layer);
        assert!(offer.at_layer);
    }
}
