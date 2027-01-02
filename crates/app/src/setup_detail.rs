//! The extras of the open setup step (`domain::setup::step_detail`): its buttons, entry fields and notes, worded for
//! the UI.

use crate::format;
use crate::setup_measure::mark_of;
use crate::{SetupActionItem, SetupInputItem};
use sailhand_core::domain::setup::{
    ActionId, Availability, InputId, StepAction, StepDetail, StepInput, StepNote, action_key,
};
use sailhand_core::sources::klipper::label;
use slint::ModelRc;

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
        ActionId::Extrude | ActionId::ExtrudeCold => "Extrude",
        ActionId::SetRotation => "Set",
        ActionId::SetRotationAgain => "Set again",
        ActionId::SaveRotation => "Save",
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
        ActionId::Extrude | ActionId::ExtrudeCold => "extrude",
        ActionId::SetRotation | ActionId::SetRotationAgain => "set",
        ActionId::SaveRotation => "save",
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
        ActionId::ExtrudeCold => Some((
            "Extrude cold",
            "The extruder is cold. Only without the nozzle: the filament has to come out freely.",
            "Extrude",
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

fn input(detail: &StepDetail, id: InputId) -> Option<&StepInput> {
    detail.inputs.iter().find(|input| input.id == id)
}

/// The text of a note; some name the entered mark or the config section, which come with the step's detail.
pub fn note_text(note: StepNote, detail: &StepDetail) -> String {
    let text = match note {
        StepNote::MarkFilament => {
            let mark = mark_of(detail).map_or_default(format::whole_length);
            return format!("Mark the filament {mark} before the inlet of the gear.");
        }
        StepNote::LengthOverLimit => {
            let limit = input(detail, InputId::ExtrudeLength)
                .and_then(|length| length.max)
                .map_or_default(format::whole_length);
            return format!(
                "Klipper takes {limit} at most: max_extrude_only_distance in [{}].",
                config_section(detail)
            );
        }
        StepNote::LengthOutOfRange => {
            let range = input(detail, InputId::ExtrudeLength).and_then(|length| length.min.zip(length.max));
            let (min, max) = range.unwrap_or_default();
            return format!("The length has to be {min:.0} to {max:.0} mm.");
        }
        StepNote::MarkTooFar => "The mark is too far away.",
        StepNote::OtherGearRuns => "Another gear is running. This one can be measured afterwards.",
        StepNote::MovePushesOn => "Filament is loaded: it is pushed on into the extruder.",
        StepNote::MarkWithinLength => "The mark has to lie further away than the length.",
        StepNote::RotationNotSaved => return format!("Until the restart. To keep it: {}.", config_line(detail)),
        StepNote::RotationIntoConfig => return format!("To keep it: {}.", config_line(detail)),
        StepNote::RotationMeasureAgain if takes_value(detail) => "More than 2 mm off: set it, then measure again.",
        StepNote::RotationMeasureAgain => "More than 2 mm off: measure again.",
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
        StepNote::ColdNeedsHeat => "Too cold: heat first, or allow [force_move] enable_force_move.",
        StepNote::FlowFactorNotNormal => "The flow factor is not 100 %; it changes the extruded length.",
        StepNote::EncoderStandsOut => "Marked: tape and encoder do not match the other measurements.",
        StepNote::CalibrateEncoderNext => "Calibrate the encoder again: Filament changer, Encoder.",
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
        StepNote::CountsForUnit => "Counts for every gate of the unit.",
        StepNote::NotForThisUnit => "Nothing to calibrate on this unit.",
        StepNote::NotForThisLane => "Nothing to calibrate on this lane.",
        StepNote::ChangerDisabled => "Happy Hare is switched off.",
        StepNote::ChangerLoaded => "Unload the filament first.",
        StepNote::LaneNotLoaded => "The lane has no filament.",
        StepNote::HubNotClear => "Filament is still in the hub.",
        StepNote::EncoderNeedsFilament => "The filament must reach through the encoder.",
        StepNote::ReferenceGate => "The first gate is the reference: measure it in Rotation distance.",
        StepNote::BowdenEstimateBelow => "Enter a little less than the real length.",
        StepNote::BowdenByHandFirst => "By hand: push the filament up to the extruder gear first.",
        StepNote::OneLanePerHub => "One lane per hub is enough.",
        StepNote::Td1TakesLong => "Moves 50 mm at a time with a pause after each.",
    };
    text.to_owned()
}

/// Where to enter the rotation distance by hand.
fn config_line(detail: &StepDetail) -> String {
    format!("rotation_distance in [{}]", config_section(detail))
}

fn config_section(detail: &StepDetail) -> &str {
    detail.rotation.as_ref().and_then(|rotation| rotation.section.as_deref()).unwrap_or_default()
}

/// Whether the open gear has a button that sets or saves the value.
fn takes_value(detail: &StepDetail) -> bool {
    let takes = |id| matches!(id, ActionId::SetRotation | ActionId::SetRotationAgain | ActionId::SaveRotation);
    detail.actions.iter().any(|action| takes(action.id))
}

/// An entry field; `shown` stays empty until a value is entered. No bound from Klipper: the keypad shows none.
pub fn input_item(input: &StepInput) -> SetupInputItem {
    let (label, unit, decimals) = match input.id {
        InputId::DriftTarget => ("Target", "°C", 0),
        InputId::ExtrudeTemperature => ("Nozzle", "°C", 0),
        InputId::ExtrudeLength => ("Length", "mm", 0),
        InputId::MarkAt => ("Mark at", "mm", 0),
        InputId::LoadGrams => ("Weight", "g", 0),
        InputId::BowdenEstimate => ("Estimate", "mm", 0),
    };
    let shown = |value: f64| match input.id {
        InputId::DriftTarget | InputId::ExtrudeTemperature => format::temperature(value, 0),
        InputId::ExtrudeLength | InputId::MarkAt => format::whole_length(value),
        InputId::BowdenEstimate => format::path_distance(value),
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
        // Typed on the keypad.
        choices: ModelRc::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sailhand_core::domain::setup::RotationChange;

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
    fn mark_and_length_are_entered_in_whole_millimetres() {
        let entered = |id| {
            let item = input_item(&StepInput { id, value: Some(470.0), min: Some(10.0), max: Some(950.0) });
            (item.label.to_string(), item.shown.to_string(), item.unit.to_string(), item.decimals)
        };
        assert_eq!(entered(InputId::MarkAt), ("Mark at".into(), "470 mm".into(), "mm".into(), 0));
        assert_eq!(entered(InputId::ExtrudeLength), ("Length".into(), "470 mm".into(), "mm".into(), 0));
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
        let text = |note| note_text(note, &StepDetail::default());
        assert_eq!(text(StepNote::PhaseNotWithProbeEndstop), "Z homes on the probe: its phase is not valid.");
        assert!(text(StepNote::EndstopsByHand).len() <= 75);
    }

    /// The step Measure with a mark, a config section and a button that takes the value, or none.
    fn measure_detail(section: &str, take: Option<ActionId>) -> StepDetail {
        let mark = StepInput { id: InputId::MarkAt, value: Some(470.0), min: None, max: None };
        let length = StepInput { id: InputId::ExtrudeLength, value: Some(450.0), min: Some(10.0), max: Some(50.0) };
        StepDetail {
            inputs: vec![mark, length],
            actions: take.map(|id| action(id, None)).into_iter().collect(),
            rotation: Some(RotationChange { section: Some(section.to_owned()), ..RotationChange::default() }),
            ..StepDetail::default()
        }
    }

    #[test]
    fn the_notes_of_a_measurement_name_mark_section_and_what_to_do() {
        let extruder = measure_detail("extruder", Some(ActionId::SetRotation));
        let lane = measure_detail("AFC_stepper lane1", None);
        let gate = measure_detail("", Some(ActionId::SaveRotation));
        for (note, detail, expected) in [
            (StepNote::MarkFilament, &extruder, "Mark the filament 470 mm before the inlet of the gear."),
            (
                StepNote::LengthOverLimit,
                &extruder,
                "Klipper takes 50 mm at most: max_extrude_only_distance in [extruder].",
            ),
            (StepNote::LengthOutOfRange, &gate, "The length has to be 10 to 50 mm."),
            (StepNote::RotationNotSaved, &extruder, "Until the restart. To keep it: rotation_distance in [extruder]."),
            (StepNote::RotationIntoConfig, &lane, "To keep it: rotation_distance in [AFC_stepper lane1]."),
            (StepNote::RotationMeasureAgain, &extruder, "More than 2 mm off: set it, then measure again."),
            (StepNote::RotationMeasureAgain, &gate, "More than 2 mm off: set it, then measure again."),
            (StepNote::RotationMeasureAgain, &lane, "More than 2 mm off: measure again."),
            (StepNote::EncoderStandsOut, &gate, "Marked: tape and encoder do not match the other measurements."),
            (StepNote::CalibrateEncoderNext, &gate, "Calibrate the encoder again: Filament changer, Encoder."),
            (StepNote::ColdNeedsHeat, &extruder, "Too cold: heat first, or allow [force_move] enable_force_move."),
            (StepNote::ReferenceGate, &gate, "The first gate is the reference: measure it in Rotation distance."),
        ] {
            let text = note_text(note, detail);
            assert_eq!(text, expected);
            assert!(text.len() <= 72, "{text}");
        }
    }

    #[test]
    fn extrude_set_and_save_are_the_words_of_a_measurement() {
        let words = |id| {
            let item = action_item(&action(id, None));
            (item.label.to_string(), item.icon.to_string())
        };
        assert_eq!(words(ActionId::Extrude), ("Extrude".into(), "extrude".into()));
        assert_eq!(words(ActionId::ExtrudeCold), ("Extrude".into(), "extrude".into()));
        assert_eq!(words(ActionId::SetRotation), ("Set".into(), "set".into()));
        assert_eq!(words(ActionId::SetRotationAgain), ("Set again".into(), "set".into()));
        assert_eq!(words(ActionId::SaveRotation), ("Save".into(), "save".into()));
    }

    #[test]
    fn extruding_cold_asks_first() {
        let cold = StepAction { confirm: true, ..action(ActionId::ExtrudeCold, None) };
        let item = action_item(&cold);
        assert_eq!(
            (item.confirm_title.as_str(), item.confirm_text.as_str(), item.confirm_button.as_str()),
            (
                "Extrude cold",
                "The extruder is cold. Only without the nozzle: the filament has to come out freely.",
                "Extrude"
            )
        );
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
