//! The extras of the open setup step (`domain::setup::step_detail`): its buttons, entry fields and notes, worded for
//! the UI.

use crate::SetupActionItem;
use sailhand_core::domain::setup::{ActionId, Availability, StepAction, StepNote};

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
    }
}

/// The word the UI picks an icon by.
fn action_icon(id: ActionId) -> &'static str {
    match id {
        ActionId::TwistX | ActionId::TwistY => "probe",
        ActionId::MeasureAdaptive => "mesh",
        ActionId::HomeXy => "home",
        ActionId::SetZ => "set",
        ActionId::DriftStart => "heat",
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
        _ => None,
    }
}

pub fn note_text(note: StepNote) -> &'static str {
    match note {
        StepNote::ProfileNotLoaded => "No profile is loaded. Klipper loads none after a restart.",
        StepNote::TwistPrerequisites => "Probe X/Y offsets must be right first. Not for dockable probes.",
        StepNote::DriveCurrentHeight => "Nozzle about 20 mm above the middle of the bed.",
        StepNote::FirstSetupZUnknown => "Z cannot home before the Z heights are measured.",
        StepNote::FirstSetupNeedsForceMove => "Needs [force_move] enable_force_move: True.",
        StepNote::TapRisk => "Nozzle clean, 3 to 10 mm above the middle of the bed. Emergency stop at hand.",
        StepNote::TapOrder => "Guess, refine, then verify; only verify keeps the threshold.",
        StepNote::DriftSamples => "Each sample is a paper test. Complete keeps the result from 3 samples.",
        StepNote::ScrewsLevel => "Every screw is under 6 minutes: the bed is level.",
        StepNote::ScrewsMeasureAgain => "Turn the screws as shown, then measure again.",
    }
}
