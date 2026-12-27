//! Macro prompts of supported projects whose content Sailhand already shows natively, so the dialog would only say it
//! twice. The prompt protocol itself ([`crate::sources::moonraker_server::prompt`]) knows nothing of projects; each
//! rule here is self-contained with its source and tests, and is removed again (function plus its entry in
//! [`RULES`]) once the project offers the same directly.

use crate::domain::macro_runs::MacroRuns;
use crate::sources::PrinterStatus;
use crate::sources::moonraker_server::prompt::Prompt;

pub use afc::hub_reset;

/// Whose command opened a prompt. Decided once when it arrives: afterwards the run it belongs to is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PromptOrigin {
    /// Another client, a macro, or not known (read from the history).
    #[default]
    Elsewhere,
    /// A calibration this display started and shows itself.
    OwnCalibration,
}

/// The origin of a prompt that just arrived.
pub fn origin(prompt: &Prompt, runs: &MacroRuns) -> PromptOrigin {
    if afc::belongs_to_run(prompt, runs) { PromptOrigin::OwnCalibration } else { PromptOrigin::Elsewhere }
}

/// What becomes of a prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Coverage {
    /// Show it as a dialog.
    Show,
    /// Leave the dialog out; `carry` holds the lines that are said nowhere else, for the place that covers it.
    Hide { carry: Vec<String> },
}

impl Coverage {
    pub fn is_hidden(&self) -> bool {
        matches!(self, Self::Hide { .. })
    }

    /// The lines to show elsewhere; none for a prompt that is shown.
    pub fn carried(self) -> Vec<String> {
        match self {
            Self::Show => Vec::new(),
            Self::Hide { carry } => carry,
        }
    }
}

/// A rule for one project's prompt: `None` if the prompt is not its own.
type Rule = fn(&Prompt, &PrinterStatus, PromptOrigin) -> Option<Coverage>;

const RULES: &[Rule] = &[happy_hare::pause_notice, afc::own_calibration];

/// Whether the prompt is shown as a dialog or covered by Sailhand's own view.
pub fn coverage(prompt: &Prompt, status: &PrinterStatus, origin: PromptOrigin) -> Coverage {
    RULES.iter().find_map(|rule| rule(prompt, status, origin)).unwrap_or(Coverage::Show)
}

mod happy_hare {
    //! Happy Hare's pause dialog, `MmuErrorDialog.show_error` in `extras/mmu/mmu_dialog.py` (`main` and
    //! `development`, 2026-11), called from `handle_mmu_error` in `mmu_controller.py` (L2663ff.). Text lines in this
    //! order: [the headline "Print is still paused", only for a repeated error] [the context] [the reason as one
    //! paragraph] [lines of `MMU_ERROR_DIALOG MSG=`] ["Fix: <pause_hint>", maybe led by "UNLOCK to restore heating,
    //! then", else `DIALOG_RESUME_HINT` without `MSG=` lines]. Footer: `ABORT|CANCEL_PRINT|error` (with `ABORT=1`),
    //! `RESUME|RESUME|warning`, `UNLOCK|MMU_UNLOCK|primary`; since 4.3.0 (`mmu_dialog.py` L116) the buttons of
    //! `MMU_ERROR_DIALOG BUTTONS=` before them. Sailhand shows the reason in the status bar and the hint on the print
    //! page (from `reason_for_pause`/`pause_hint`), Resume and Cancel on the print page and Unlock in the MMU strip.

    use super::{Coverage, PromptOrigin};
    use crate::sources::PrinterStatus;
    use crate::sources::moonraker_server::prompt::{Prompt, PromptItem};

    const TITLE: &str = "Happy Hare Pause Notice";
    const STANDARD_GCODES: [&str; 3] = ["CANCEL_PRINT", "RESUME", "MMU_UNLOCK"];
    const STILL_PAUSED: &str = "Print is still paused";
    const RESUME_HINT: &str =
        "After fixing, press RESUME to continue printing (UNLOCK restores the nozzle temperature first)";
    const FIX_PREFIX: &str = "Fix:";

    /// Hidden while only the standard buttons are in it; the lines not stated by the reason go to the print page.
    pub(super) fn pause_notice(prompt: &Prompt, status: &PrinterStatus, _: PromptOrigin) -> Option<Coverage> {
        let mmu = status.happy_hare()?;
        if prompt.title != TITLE {
            return None;
        }
        if !only_standard_buttons(prompt) {
            return Some(Coverage::Show);
        }
        let reason = normalized(&mmu.reason_for_pause);
        let carry = prompt
            .items
            .iter()
            .filter_map(|item| match item {
                PromptItem::Text(text) => Some(text.trim()),
                PromptItem::Buttons(_) => None,
            })
            .filter(|line| is_extra_line(line, &reason))
            .map(str::to_owned)
            .collect();
        Some(Coverage::Hide { carry })
    }

    fn only_standard_buttons(prompt: &Prompt) -> bool {
        let body_buttons = prompt.items.iter().any(|item| matches!(item, PromptItem::Buttons(_)));
        !body_buttons && prompt.footer.iter().all(|button| STANDARD_GCODES.contains(&button.gcode.as_str()))
    }

    /// A line of `MSG=`, or one the reason does not hold (a new reason after a repeated error).
    fn is_extra_line(line: &str, reason: &str) -> bool {
        let line_key = normalized(line);
        !line_key.is_empty()
            && !line.starts_with(FIX_PREFIX)
            && line != RESUME_HINT
            && line != STILL_PAUSED
            && !reason.contains(&line_key)
    }

    /// Letters and digits only, lower case: Happy Hare flattens whitespace and adds full stops for the dialog.
    fn normalized(text: &str) -> String {
        text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
    }
}

mod afc {
    //! The dialogs at the end of `CALIBRATE_AFC` (`AFC_functions.py` `_afc_cali_comp` L1186-1210, `_afc_cali_fail`
    //! L1214-1250 at 790e74d): "AFC Calibration" or "TD-1 Calibration" asks for more calibrations, "… Failed" names the
    //! lane and may offer `AFC_LANE_RESET`. AFC's menu to choose a unit is titled "AFC Calibration" too, so the buttons
    //! decide as well. The setup helper shows the result, the error and the reset itself.

    use super::{Coverage, PromptOrigin};
    use crate::domain::macro_runs::MacroRuns;
    use crate::domain::setup::changer::{HubReset, parameter};
    use crate::sources::PrinterStatus;
    use crate::sources::afc::{CALIBRATE, LANE_RESET};
    use crate::sources::moonraker_server::prompt::{Prompt, PromptButton, PromptItem};

    const COMPLETED_TITLES: [&str; 2] = ["AFC Calibration", "TD-1 Calibration"];
    const FAILED_TITLES: [&str; 3] =
        ["AFC Calibration Failed", "AFC Bowden Calibration Failed", "TD-1 Calibration Failed"];
    /// The answer "No" to more calibrations; only the completed dialog has it.
    const DONE_GCODE: &str = "AFC_HAPPY_P";
    /// `LANE=all`: every lane of the unit.
    const ALL_LANES: &str = "all";

    pub(super) fn own_calibration(prompt: &Prompt, _: &PrinterStatus, origin: PromptOrigin) -> Option<Coverage> {
        (origin == PromptOrigin::OwnCalibration && ends_calibration(prompt))
            .then(|| Coverage::Hide { carry: Vec::new() })
    }

    /// Whether the prompt ends the calibration this display is running. The lane must fit too: our command may still
    /// wait in Klipper's queue behind one from another client.
    pub(super) fn belongs_to_run(prompt: &Prompt, runs: &MacroRuns) -> bool {
        let Some(run) = runs.last(CALIBRATE).filter(|run| run.is_running()) else { return false };
        let lane = ["LANE", "BOWDEN", "TD1"].iter().find_map(|name| parameter(&run.script, name));
        ends_calibration(prompt) && lane.is_some_and(|lane| lane == ALL_LANES || names_lane(prompt, lane))
    }

    fn ends_calibration(prompt: &Prompt) -> bool {
        let title = prompt.title.trim();
        let completed = COMPLETED_TITLES.contains(&title) && buttons(prompt).any(|button| calls(button, DONE_GCODE));
        completed || FAILED_TITLES.contains(&title)
    }

    fn names_lane(prompt: &Prompt, lane: &str) -> bool {
        let is_name = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
        prompt.items.iter().any(|item| match item {
            PromptItem::Text(text) => text.split(|c| !is_name(c)).any(|word| word == lane),
            PromptItem::Buttons(_) => false,
        })
    }

    /// The reset a failed calibration offers, as AFC wrote it.
    pub fn hub_reset(prompt: &Prompt) -> Option<HubReset> {
        let button = buttons(prompt).find(|button| calls(button, LANE_RESET))?;
        Some(HubReset { lane: parameter(&button.gcode, "LANE")?.to_owned(), script: button.gcode.clone() })
    }

    fn calls(button: &PromptButton, command: &str) -> bool {
        button.gcode.split_whitespace().next() == Some(command)
    }

    fn buttons(prompt: &Prompt) -> impl Iterator<Item = &PromptButton> {
        let body = prompt.items.iter().flat_map(|item| match item {
            PromptItem::Buttons(buttons) => buttons.as_slice(),
            PromptItem::Text(_) => &[],
        });
        body.chain(&prompt.footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::happy_hare::MmuStatus;
    use crate::sources::moonraker_server::prompt::{PromptButton, PromptItem, PromptStyle};
    use std::assert_matches;

    const REASON: &str = "Runout at gate 1\nwhile loading";

    fn status_with_happy_hare() -> PrinterStatus {
        PrinterStatus {
            mmu: Some(MmuStatus {
                version: "4.1.0".into(),
                enabled: true,
                reason_for_pause: REASON.into(),
                ..MmuStatus::default()
            }),
            ..PrinterStatus::default()
        }
    }

    fn button(label: &str, gcode: &str, style: PromptStyle) -> PromptButton {
        PromptButton { label: label.into(), gcode: gcode.into(), style: Some(style) }
    }

    /// The notice as `show_error` builds it, with the abort button and one `MSG=` line.
    fn notice(lines: &[&str]) -> Prompt {
        Prompt {
            title: "Happy Hare Pause Notice".into(),
            items: lines.iter().map(|line| PromptItem::Text((*line).into())).collect(),
            footer: vec![
                button("ABORT", "CANCEL_PRINT", PromptStyle::Error),
                button("RESUME", "RESUME", PromptStyle::Warning),
                button("UNLOCK", "MMU_UNLOCK", PromptStyle::Primary),
            ],
        }
    }

    #[test]
    fn the_notice_is_hidden_and_carries_only_the_msg_lines() {
        let prompt = notice(&[
            "Print is still paused",
            "Runout at gate 1. While loading.",
            "Check the spool holder",
            "Fix: UNLOCK to restore heating, then reload gate 1",
        ]);

        let coverage = coverage(&prompt, &status_with_happy_hare(), PromptOrigin::Elsewhere);

        assert_eq!(coverage, Coverage::Hide { carry: vec!["Check the spool holder".into()] });
    }

    #[test]
    fn the_standard_resume_hint_is_not_carried() {
        let prompt = notice(&[
            "Runout at gate 1 while loading",
            "After fixing, press RESUME to continue printing (UNLOCK restores the nozzle temperature first)",
        ]);

        assert_eq!(
            coverage(&prompt, &status_with_happy_hare(), PromptOrigin::Elsewhere),
            Coverage::Hide { carry: vec![] }
        );
    }

    #[test]
    fn a_new_reason_after_a_repeated_error_is_carried() {
        let prompt = notice(&["Print is still paused", "Gate 2 is empty."]);

        assert_eq!(
            coverage(&prompt, &status_with_happy_hare(), PromptOrigin::Elsewhere).carried(),
            ["Gate 2 is empty."]
        );
    }

    #[test]
    fn own_buttons_show_the_dialog() {
        let mut prompt = notice(&["Runout at gate 1"]);
        prompt.footer.insert(0, button("Purge", "PURGE_TOOL", PromptStyle::Secondary));

        assert_eq!(coverage(&prompt, &status_with_happy_hare(), PromptOrigin::Elsewhere), Coverage::Show);
    }

    #[test]
    fn without_happy_hare_the_notice_is_shown() {
        let prompt = notice(&["Runout at gate 1"]);

        assert_eq!(coverage(&prompt, &PrinterStatus::default(), PromptOrigin::Elsewhere), Coverage::Show);
    }

    #[test]
    fn other_prompts_are_shown() {
        let mut prompt = notice(&["Runout at gate 1"]);
        prompt.title = "Filament change".into();

        assert_eq!(coverage(&prompt, &status_with_happy_hare(), PromptOrigin::Elsewhere), Coverage::Show);
    }

    const CANCEL: &str = "RESPOND TYPE=command MSG=action:prompt_end";

    fn running(script: &str) -> MacroRuns {
        let mut runs = MacroRuns::default();
        runs.start(1, script, 0.0);
        runs
    }

    /// `_afc_cali_comp` (`AFC_functions.py` L1186-1210 at 790e74d).
    fn completed(lane: &str) -> Prompt {
        Prompt {
            title: "AFC Calibration".into(),
            items: vec![
                PromptItem::Text(format!("Calibration was completed for {lane}.")),
                PromptItem::Text("Would you like to do more calibrations?".into()),
                PromptItem::Buttons(vec![
                    button("Yes", "AFC_Calibration", PromptStyle::Primary),
                    button("No", "AFC_HAPPY_P STEP='AFC Calibration'", PromptStyle::Info),
                ]),
            ],
            footer: vec![button("Cancel", CANCEL, PromptStyle::Info)],
        }
    }

    /// `_afc_cali_fail` (`AFC_functions.py` L1214-1250 at 790e74d).
    fn failed(lane: &str) -> Prompt {
        let reset = format!("AFC_LANE_RESET LANE={lane} DISTANCE=50");
        Prompt {
            title: "AFC Bowden Calibration Failed".into(),
            items: vec![
                PromptItem::Text(format!("AFC Bowden Calibration Failed for {lane}. First: reset lane")),
                PromptItem::Buttons(vec![button("Reset lane", &reset, PromptStyle::Primary)]),
            ],
            footer: vec![button("Cancel", CANCEL, PromptStyle::Info)],
        }
    }

    #[test]
    fn the_end_of_an_own_calibration_is_hidden() {
        let runs = running("CALIBRATE_AFC BOWDEN=lane1");
        for prompt in [completed("lane1"), failed("lane1")] {
            let origin = origin(&prompt, &runs);
            assert_eq!(origin, PromptOrigin::OwnCalibration);
            assert_matches!(coverage(&prompt, &PrinterStatus::default(), origin), Coverage::Hide { .. });
        }
        assert_eq!(
            origin(&completed("lane7"), &running("CALIBRATE_AFC LANE=all UNIT=T")),
            PromptOrigin::OwnCalibration
        );
    }

    #[test]
    fn a_calibration_from_elsewhere_keeps_its_dialog() {
        assert_eq!(origin(&completed("lane1"), &MacroRuns::default()), PromptOrigin::Elsewhere);
        let other_lane = running("CALIBRATE_AFC LANE=lane1");
        assert_eq!(origin(&completed("lane10"), &other_lane), PromptOrigin::Elsewhere, "another lane's calibration");
        let mut over = running("CALIBRATE_AFC LANE=lane1");
        over.finish(1, None, 1.0, None);
        assert_eq!(origin(&completed("lane1"), &over), PromptOrigin::Elsewhere);
        assert_eq!(coverage(&completed("lane1"), &PrinterStatus::default(), PromptOrigin::Elsewhere), Coverage::Show);
    }

    #[test]
    fn the_menu_with_the_same_title_is_shown() {
        let mut menu = completed("lane1");
        menu.items[2] = PromptItem::Buttons(vec![button("T", "UNIT_CALIBRATION UNIT=T", PromptStyle::Primary)]);
        assert_eq!(origin(&menu, &running("CALIBRATE_AFC LANE=lane1")), PromptOrigin::Elsewhere);
    }

    #[test]
    fn a_failure_hands_on_the_reset_it_offers() {
        let reset = hub_reset(&failed("lane2")).unwrap();
        assert_eq!((reset.lane.as_str(), reset.script.as_str()), ("lane2", "AFC_LANE_RESET LANE=lane2 DISTANCE=50"));
        assert_eq!(hub_reset(&completed("lane2")), None);
    }
}
