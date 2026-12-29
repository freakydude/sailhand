//! The extras of the open setup step (`domain::setup::step_detail`): its buttons, entry fields and notes, worded for
//! the UI.

use crate::format;
use crate::{SetupActionItem, SetupInputItem};
use sailhand_core::domain::setup::{ActionId, Availability, InputId, StepAction, StepInput, StepNote, action_key};
use sailhand_core::sources::klipper::label;

/// A button with its label, icon word and, where the core asks first, the question.
pub fn action_item(action: &StepAction) -> SetupActionItem {
    let (title, text, button) = confirmation(action.id).filter(|_| action.confirm).unwrap_or_default();
    SetupActionItem {
        key: action_key(action).into(),
        label: action_label(action).into(),
        icon: action_icon(action.id).into(),
        enabled: action.availability == Availability::Ready,
        confirm_title: title.into(),
        confirm_text: text.into(),
        confirm_button: button.into(),
    }
}

/// The button's text; one of several of a kind (a stepper, an accelerometer) is named by its subject.
fn action_label(action: &StepAction) -> String {
    let subject = action.subject.as_deref().map(label);
    match (action.id, subject) {
        (ActionId::Buzz | ActionId::QueryAccelerometer | ActionId::PhaseCalibrate, Some(subject)) => subject,
        (id, _) => fixed_label(id).to_owned(),
    }
}

fn fixed_label(id: ActionId) -> &'static str {
    match id {
        ActionId::TwistX => "Measure X",
        ActionId::TwistY => "Measure Y",
        ActionId::MeasureAdaptive => "Adaptive",
        ActionId::DriveCurrent => "Drive current",
        ActionId::CentreNozzle => "Centre nozzle",
        ActionId::CentreSensor => "Centre sensor",
        ActionId::HomeXy => "Home X Y",
        ActionId::HomeToWorkingHeight => "Home, Z 20",
        ActionId::HomeToTapHeight => "Home, Z 5",
        ActionId::ReleaseZ => "Release Z",
        ActionId::SetZ => "20 mm above bed",
        ActionId::HomeAndLevel => "Home, level",
        ActionId::SaveConfig => "Save config",
        ActionId::PaperTest => "Paper test",
        ActionId::ApplyOffset => "Apply offset",
        ActionId::ApplyToProbe => "Apply to probe",
        ActionId::ApplyToTap => "Apply to tap",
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
        ActionId::QueryEndstops | ActionId::QueryProbe => "Query",
        ActionId::Buzz => "Buzz",
        ActionId::PinDown => "Pin down",
        ActionId::PinUp => "Pin up",
        ActionId::TouchMode => "Touch mode",
        ActionId::ProbeAccuracy => "Accuracy",
        ActionId::ProbePoint => "Probe",
        ActionId::LiftZ => "Lift Z",
        ActionId::NozzleHere => "Nozzle on mark",
        ActionId::LoadCellDiagnose => "Diagnose",
        ActionId::LoadCellCalibrate => "Start",
        ActionId::LoadCellTare => "Tare",
        ActionId::LoadCellGrams => "Calibrate",
        ActionId::LoadCellAccept => "Accept",
        ActionId::LoadCellAbort => "Abort",
        ActionId::TestTap => "Test tap",
        ActionId::BedTilt | ActionId::DeltaCalibrate => "Measure",
        ActionId::PhaseReport => "Read phases",
        ActionId::PhaseCalibrate => "Keep phase",
        ActionId::SelectGate => "Select gate",
        ActionId::MoveFilament => "Move",
        ActionId::SetGear => "Set",
        ActionId::MeasureEncoder | ActionId::MeasureBowden | ActionId::MeasureLane | ActionId::MeasureTd1 => "Measure",
        ActionId::MeasureGate => "This gate",
        ActionId::MeasureGates => "All gates",
        ActionId::BowdenByHand => "By hand",
        ActionId::MeasureLanes => "All lanes",
        ActionId::BackToHub => "Back to hub",
    }
}

/// The word the UI picks an icon by.
fn action_icon(id: ActionId) -> &'static str {
    match id {
        ActionId::TwistX | ActionId::TwistY => "probe",
        ActionId::MeasureAdaptive => "mesh",
        ActionId::HomeXy | ActionId::HomeToWorkingHeight | ActionId::HomeToTapHeight => "home",
        ActionId::HomeAndLevel => "level",
        ActionId::ReleaseZ | ActionId::SetZ | ActionId::SaveConfig | ActionId::ApplyOffset | ActionId::ApplyToTap => {
            "set"
        }
        ActionId::DriftStart | ActionId::Heat => "heat",
        ActionId::HeatOff => "off",
        ActionId::DriftAbort | ActionId::LoadCellAbort => "stop",
        ActionId::Extrude | ActionId::MoveFilament => "extrude",
        ActionId::SetRotation | ActionId::SetRotationAgain | ActionId::SetGear => "set",
        ActionId::QueryAccelerometer
        | ActionId::AxesNoise
        | ActionId::ShaperX
        | ActionId::ShaperY
        | ActionId::QueryEndstops
        | ActionId::QueryProbe
        | ActionId::LiftZ
        | ActionId::NozzleHere
        | ActionId::LoadCellDiagnose
        | ActionId::LoadCellCalibrate
        | ActionId::PhaseReport
        | ActionId::SelectGate
        | ActionId::MeasureEncoder
        | ActionId::MeasureGate
        | ActionId::MeasureGates
        | ActionId::MeasureBowden
        | ActionId::BowdenByHand
        | ActionId::MeasureLane
        | ActionId::MeasureLanes
        | ActionId::MeasureTd1
        | ActionId::BackToHub => "run",
        ActionId::Buzz => "buzz",
        ActionId::LoadCellTare | ActionId::LoadCellGrams | ActionId::LoadCellAccept | ActionId::PhaseCalibrate => "set",
        ActionId::PinDown
        | ActionId::PinUp
        | ActionId::TouchMode
        | ActionId::ProbeAccuracy
        | ActionId::ProbePoint
        | ActionId::TestTap
        | ActionId::BedTilt
        | ActionId::DeltaCalibrate
        | ActionId::DriveCurrent
        | ActionId::CentreNozzle
        | ActionId::CentreSensor
        | ActionId::PaperTest
        | ActionId::ApplyToProbe
        | ActionId::TapZHeights
        | ActionId::TapGuess
        | ActionId::TapRefine
        | ActionId::TapVerify
        | ActionId::DriftNext
        | ActionId::DriftComplete => "probe",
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
            "20 mm above bed",
            "The nozzle must stand about 20 mm above the bed now. Klipper takes this as Z 25 mm without measuring it: \
             take care with moves down until the Z heights are saved.",
            "Set",
        )),
        ActionId::ReleaseZ => Some((
            "Release Z",
            "Klipper takes the nozzle as being at the top, so it can go all the way down. Nothing stops it at the bed: \
             watch it and keep the emergency stop at hand.",
            "Release",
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
        ActionId::MeasureLane => Some((
            "Measure lane",
            "The filament is ejected first. The lane is measured when you put it in again.",
            "Start",
        )),
        ActionId::MeasureLanes => {
            Some(("All lanes", "Every lane of this unit is measured, one after another.", "Start"))
        }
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
        StepNote::TwistRedoZOffset => "Measure the Z offset again afterwards.",
        StepNote::PaperTestNotSaved => "The paper test counts only after Save config.",
        StepNote::ApplyReplacesPaperTest => "Applying replaces the paper test that is not saved yet.",
        StepNote::DriveCurrentHeight => "Sensor about 20 mm above the middle of the bed.",
        StepNote::ZCannotHome => "Z cannot home before the Z heights are saved.",
        StepNote::ZNotMeasured => "Z is not measured: nothing stops the nozzle at the bed.",
        StepNote::ReleaseOnlyIfWrong => "Release Z only if the saved Z heights are wrong.",
        StepNote::ReleaseNeedsForceMove => "Releasing Z needs [force_move] enable_force_move: True.",
        StepNote::PositionFirst => "Z is unknown: do the step Position first.",
        StepNote::SaveToUse => "Takes effect after Save config, which restarts Klipper.",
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
        StepNote::ShaperRisk => "Strong vibrations. Emergency stop at hand; do not repeat often.",
        StepNote::HomeFirst => "Home X and Y first.",
        StepNote::MaxAccelByHand => "Set max_accel in [printer] by hand, at most the value shown.",
        StepNote::EndstopsByHand => "Off the endstops all read open; press one at a time and query again.",
        StepNote::EndstopsNotLoadCellProbe => "Z homes on the load cell probe: it always reads open here.",
        StepNote::BuzzMidway => "Move the axis to the middle first; the motor moves 1 mm ten times.",
        StepNote::BuzzNoFilament => "Buzz an extruder only without filament in it.",
        StepNote::BlTouchOrder => "Pin down, touch mode, query; push the pin up, query; pin up.",
        StepNote::ProbeOffsetSteps => "Mark the bed, probe it, lift Z, put the nozzle on the mark.",
        StepNote::ProbeOffsetByHand => "Enter x_offset and y_offset in the probe's section, then RESTART.",
        StepNote::LoadCellCalibrateSteps => "Remove all load and tare, put a known weight on, enter it, accept.",
        StepNote::LoadCellNozzle => "Nozzle at about 140 °C, clean and not oozing.",
        StepNote::TiltRedoZOffset => "After a tilt change measure the Z offset and any bed mesh again.",
        StepNote::DeltaAfterSave => "Delta values take effect after SAVE_CONFIG.",
        StepNote::PhaseHomeOften => "Home at least five times from different places first.",
        StepNote::PhaseNoStats => "Klipper has no phases yet: home at least once.",
        StepNote::PhaseReportFirst => "Read the phases first; they name the steppers to keep.",
        StepNote::PhaseNotWithProbeEndstop => "Z homes on the probe: its phase is not valid.",
        StepNote::PhaseSaveDropsOptions => "SAVE_CONFIG replaces the whole [endstop_phase] section; restart after.",
        StepNote::GateNotSelected => "Another gate is selected.",
        StepNote::CutFilamentFlush => "Cut the filament flush at the gate, move it, then measure what came out.",
        StepNote::MovePushesOn => "Filament is loaded: it is pushed on into the extruder.",
        StepNote::MoveFilamentFirst => "Move the filament first.",
        StepNote::CountsForUnit => "Counts for every gate of the unit.",
        StepNote::NotForThisUnit => "Nothing to calibrate on this unit.",
        StepNote::NotForThisLane => "Nothing to calibrate on this lane.",
        StepNote::ChangerDisabled => "Happy Hare is switched off.",
        StepNote::ChangerLoaded => "Unload the filament first.",
        StepNote::LaneNotLoaded => "The lane has no filament.",
        StepNote::HubNotClear => "Filament is still in the hub.",
        StepNote::EncoderNeedsFilament => "The filament must reach through the encoder.",
        StepNote::ReferenceGate => "The first gate is the reference, set in the gear step.",
        StepNote::BowdenEstimateBelow => "Enter a little less than the real length.",
        StepNote::BowdenByHandFirst => "By hand: push the filament up to the extruder gear first.",
        StepNote::OneLanePerHub => "One lane per hub is enough.",
        StepNote::Td1TakesLong => "Moves 50 mm at a time with a pause after each.",
    }
}

/// An entry field; `shown` stays empty until a value is entered. No bound from Klipper: the keypad shows none.
pub fn input_item(input: &StepInput) -> SetupInputItem {
    let (label, unit, decimals) = match input.id {
        InputId::DriftTarget => ("Target", "°C", 0),
        InputId::ExtrudeTemperature => ("Nozzle", "°C", 0),
        InputId::ExtrudeLength => ("Length", "mm", 0),
        InputId::RestToMark => ("Left to mark", "mm", 1),
        InputId::LoadGrams => ("Weight", "g", 0),
        InputId::FilamentLength => ("Length", "mm", 0),
        InputId::MeasuredLength => ("Measured", "mm", 1),
        InputId::BowdenEstimate => ("Estimate", "mm", 0),
    };
    let shown = |value: f64| match input.id {
        InputId::DriftTarget | InputId::ExtrudeTemperature => format::temperature(value, 0),
        InputId::ExtrudeLength
        | InputId::RestToMark
        | InputId::FilamentLength
        | InputId::MeasuredLength
        | InputId::BowdenEstimate => format::path_distance(value),
        InputId::LoadGrams => format::filament_weight(value),
    };
    SetupInputItem {
        key: input.id.key().into(),
        label: label.into(),
        value: input.value.unwrap_or_default() as f32,
        shown: input.value.map_or_default(shown).into(),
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

    fn action(id: ActionId, subject: Option<&str>) -> StepAction {
        StepAction {
            id,
            subject: subject.map(str::to_owned),
            command: sailhand_core::Command::RunGcode { script: String::new() },
            availability: Availability::Ready,
            confirm: false,
        }
    }

    #[test]
    fn a_buzz_button_is_keyed_and_named_by_its_stepper() {
        let x = action_item(&action(ActionId::Buzz, Some("stepper_x")));
        let y = action_item(&action(ActionId::Buzz, Some("stepper_y")));
        assert_eq!((x.key.as_str(), x.label.as_str(), x.icon.as_str()), ("buzz:stepper_x", "Stepper X", "buzz"));
        assert_eq!(y.key.as_str(), "buzz:stepper_y");
        assert_eq!(action_item(&action(ActionId::QueryAccelerometer, None)).label, "Query");
        assert_eq!(action_item(&action(ActionId::QueryAccelerometer, Some("lis2dw toolhead"))).label, "Toolhead");
    }

    #[test]
    fn every_note_reads_as_one_short_sentence() {
        assert_eq!(note_text(StepNote::PhaseNotWithProbeEndstop), "Z homes on the probe: its phase is not valid.");
        assert!(note_text(StepNote::EndstopsByHand).len() <= 75);
    }

    #[test]
    fn ejecting_a_lane_asks_first() {
        let mut eject = action(ActionId::MeasureLane, None);
        assert_eq!(action_item(&eject).confirm_title, "", "AFC only moves the filament to the hub and back");
        eject.confirm = true;
        let item = action_item(&eject);
        assert_eq!((item.label.as_str(), item.confirm_title.as_str()), ("Measure", "Measure lane"));
        assert!(item.confirm_text.contains("ejected"));
    }

    #[test]
    fn the_calibration_weight_is_entered_in_whole_grams() {
        let input = StepInput { id: InputId::LoadGrams, value: Some(500.0), min: Some(50.0), max: Some(25000.0) };
        let item = input_item(&input);
        assert_eq!((item.label.as_str(), item.unit.as_str(), item.decimals), ("Weight", "g", 0));
        assert_eq!(item.shown, format::filament_weight(500.0));
    }
}
