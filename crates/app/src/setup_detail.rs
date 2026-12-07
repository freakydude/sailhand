//! The extras of the open setup step (`domain::setup::step_detail`): its buttons, entry fields and notes, worded for
//! the UI.

use crate::format;
use crate::{SetupActionItem, SetupInputItem};
use sailhand_core::domain::setup::{ActionId, Availability, InputId, StepAction, StepInput, StepNote};

/// A button with its label, icon word and, where the core asks first, the question.
pub fn action_item(action: &StepAction) -> SetupActionItem {
    let (title, text, button) = confirmation(action.id).filter(|_| action.confirm).unwrap_or_default();
    SetupActionItem {
        key: action.id.key().into(),
        label: action_label(action.id).into(),
        icon: action_icon(action.id).into(),
        enabled: action.availability == Availability::Ready,
        confirm_title: title.into(),
        confirm_text: text.into(),
        confirm_button: button.into(),
    }
}

fn action_label(id: ActionId) -> &'static str {
    match id {
        ActionId::TwistX => "Measure X",
        ActionId::TwistY => "Measure Y",
        ActionId::MeasureAdaptive => "Adaptive",
        ActionId::DriveCurrent => "Drive current",
        ActionId::CentreNozzle => "Nozzle to centre",
        ActionId::CentreSensor => "Sensor to centre",
        ActionId::HomeXy => "Home X Y",
        ActionId::SetZ => "Set Z 25 mm",
        ActionId::PaperTest => "Paper test",
        ActionId::TapZHeights => "Tap",
        ActionId::TapGuess => "Guess",
        ActionId::TapRefine => "Refine",
        ActionId::TapVerify => "Verify",
        ActionId::DriftStart => "Start",
        ActionId::DriftNext => "Next",
        ActionId::DriftComplete => "Complete",
        ActionId::DriftAbort => "Abort",
        ActionId::Heat => "Heat",
        ActionId::HeatOff => "Off",
        ActionId::Extrude => "Extrude",
        ActionId::SetRotation => "Set",
        ActionId::SetRotationAgain => "Set again",
        ActionId::QueryAccelerometer => "Query",
        ActionId::AxesNoise => "Noise",
        ActionId::ShaperX => "Measure X",
        ActionId::ShaperY => "Measure Y",
    }
}

/// The word the UI picks an icon by.
fn action_icon(id: ActionId) -> &'static str {
    match id {
        ActionId::TwistX | ActionId::TwistY => "probe",
        ActionId::MeasureAdaptive => "mesh",
        ActionId::HomeXy => "home",
        ActionId::SetZ => "set",
        ActionId::DriftStart | ActionId::Heat | ActionId::HeatOff => "heat",
        ActionId::Extrude => "extrude",
        ActionId::SetRotation | ActionId::SetRotationAgain => "set",
        ActionId::QueryAccelerometer | ActionId::AxesNoise | ActionId::ShaperX | ActionId::ShaperY => "run",
        ActionId::DriveCurrent
        | ActionId::CentreNozzle
        | ActionId::CentreSensor
        | ActionId::PaperTest
        | ActionId::TapZHeights
        | ActionId::TapGuess
        | ActionId::TapRefine
        | ActionId::TapVerify
        | ActionId::DriftNext
        | ActionId::DriftComplete
        | ActionId::DriftAbort => "probe",
    }
}

/// Title, text and button of the question before the action.
fn confirmation(id: ActionId) -> Option<(&'static str, &'static str, &'static str)> {
    match id {
        ActionId::TwistX => Some((
            "Axis twist X",
            "Probes along X, then a paper test at each point. Starting clears the X compensation; after an abort it \
             stays off until Klipper restarts.",
            "Start",
        )),
        ActionId::TwistY => Some((
            "Axis twist Y",
            "Probes along Y, then a paper test at each point. Starting clears the Y compensation; after an abort it \
             stays off until Klipper restarts.",
            "Start",
        )),
        ActionId::SetZ => Some((
            "Set Z 25 mm",
            "Put the nozzle about 20 mm above the bed by hand first. Klipper then takes it as Z 25 mm without \
             knowing it: avoid moves down until the Z heights are measured.",
            "Set",
        )),
        ActionId::TapZHeights => Some((
            "Z heights by tap",
            "The nozzle touches the bed. It must be clean; keep the emergency stop at hand.",
            "Start",
        )),
        ActionId::SetRotation => Some((
            "Set rotation distance",
            "Klipper uses the new value at once. A restart brings back the configured one: copy the value into the \
             config.",
            "Set",
        )),
        ActionId::ShaperX => Some(("Measure X", SHAKE_WARNING, "Start")),
        ActionId::ShaperY => Some(("Measure Y", SHAKE_WARNING, "Start")),
        _ => None,
    }
}

/// One axis sweeps 5 to 135 Hz at 1 Hz per second (`resonance_tester.py` l.59-78).
const SHAKE_WARNING: &str =
    "The machine shakes hard for about two minutes. Watch it and keep the emergency stop at hand.";

pub fn note_text(note: StepNote) -> &'static str {
    match note {
        StepNote::ProfileNotLoaded => "No profile is loaded. Klipper loads none after a restart.",
        StepNote::TwistPrerequisites => "Probe X/Y offsets must be right first. Not for dockable probes.",
        StepNote::DriveCurrentHeight => "Nozzle about 20 mm above the middle of the bed.",
        StepNote::FirstSetupZUnknown => "Z cannot home before the Z heights are measured.",
        StepNote::FirstSetupNeedsForceMove => "Needs [force_move] enable_force_move: True.",
        StepNote::TapRisk => "Nozzle clean, over the middle of the bed. Emergency stop at hand.",
        StepNote::TapOrder => "Guess, refine, then verify; only verify keeps the threshold.",
        StepNote::TapHeightOff => "The toolhead is not 3 to 10 mm above the bed.",
        StepNote::DriftSamples => "Each sample is a paper test. Complete keeps the result from 3 samples.",
        StepNote::ScrewsLevel => "Every screw is under 6 minutes: the bed is level.",
        StepNote::ScrewsMeasureAgain => "Turn the screws as shown, then measure again.",
        StepNote::ExtruderNotActive => "Only the active extruder extrudes.",
        StepNote::FlowFactorNotNormal => "The flow factor is not 100 %; it changes the extruded length.",
        StepNote::MarkFilament => "Mark the filament at the mark distance above the extruder inlet.",
        StepNote::ExtrudeFirst => "Extrude a measured length first.",
        StepNote::RotationNotSaved => "Takes effect at once; SAVE_CONFIG does not keep it.",
        StepNote::RotationMeasureAgain => "More than 2 mm off: set it, then measure again.",
        StepNote::NoiseHigh => "Noise of 1000 or more: check how the sensor is mounted and wired.",
        StepNote::ShaperRisk => "Strong vibrations. Emergency stop at hand; do not repeat often.",
        StepNote::HomeFirst => "Home X and Y first.",
        StepNote::MaxAccelByHand => "Set max_accel in [printer] by hand, at most the value shown.",
    }
}

/// An entry field; `shown` stays empty until a value is entered. No bound from Klipper: the keypad shows none.
pub fn input_item(input: &StepInput) -> SetupInputItem {
    let (label, unit, decimals) = match input.id {
        InputId::DriftTarget => ("Target", "°C", 0),
        InputId::ExtrudeTemperature => ("Nozzle", "°C", 0),
        InputId::ExtrudeLength => ("Length", "mm", 0),
        InputId::RestToMark => ("Left to mark", "mm", 1),
    };
    let shown = |value: f64| match input.id {
        InputId::DriftTarget | InputId::ExtrudeTemperature => format::temperature(value, 0),
        InputId::ExtrudeLength | InputId::RestToMark => format::path_distance(value),
    };
    SetupInputItem {
        key: input.id.key().into(),
        label: label.into(),
        value: input.value.unwrap_or_default() as f32,
        shown: input.value.map(shown).unwrap_or_default().into(),
        unit: unit.into(),
        min: input.min.unwrap_or_default() as f32,
        max: input.max.unwrap_or_default() as f32,
        decimals,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entered_target_is_shown_and_an_empty_one_is_not() {
        let mut input = StepInput { id: InputId::DriftTarget, value: None, min: Some(36.0), max: Some(120.0) };
        let empty = input_item(&input);
        assert_eq!((empty.key.as_str(), empty.shown.as_str(), empty.unit.as_str()), ("drift_target", "", "°C"));
        assert_eq!((empty.min, empty.max), (36.0, 120.0));
        input.value = Some(70.0);
        assert_eq!(input_item(&input).shown, format::temperature(70.0, 0));
    }

    #[test]
    fn the_rest_to_the_mark_is_entered_in_tenths_of_a_millimetre() {
        let input = StepInput { id: InputId::RestToMark, value: Some(23.5), min: Some(0.0), max: Some(120.0) };
        let item = input_item(&input);
        assert_eq!((item.unit.as_str(), item.decimals), ("mm", 1));
        assert_eq!(item.shown, format::path_distance(23.5));
    }
}
