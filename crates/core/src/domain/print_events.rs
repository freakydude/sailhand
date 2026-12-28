//! The changes of a print the display follows on its own, wherever they were started: it shows the print page and
//! wakes the screen (Frank, 2026-12-09).

use crate::sources::klipper::PrintState;

/// A print started, paused, resumed or ended (complete, cancelled, error). Going back to `standby` only clears the
/// last job and is none; neither is a state seen for the first time (after connecting), which has no `before`.
pub fn is_print_event(before: PrintState, now: PrintState) -> bool {
    before != now && now != PrintState::Standby
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_pause_resume_and_every_end_are_events() {
        use PrintState::{Cancelled, Complete, Error, Paused, Printing, Standby};
        let events = [
            (Standby, Printing),
            (Printing, Paused),
            (Paused, Printing),
            (Printing, Complete),
            (Paused, Cancelled),
            (Printing, Error),
            (Complete, Printing),
        ];
        for (before, now) in events {
            assert!(is_print_event(before, now), "{before:?} → {now:?}");
        }
        for ended in [Complete, Cancelled, Error] {
            assert!(!is_print_event(ended, Standby), "clearing the last job: {ended:?}");
        }
        assert!(!is_print_event(Printing, Printing));
    }
}
