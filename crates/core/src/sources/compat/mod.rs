//! Compatibility with older forms of the projects Sailhand talks to (Happy Hare, AFC, Moonraker; none for
//! Klipper at present).
//!
//! The rest of the program knows only the newest form. Only the modules below compare versions or check which variant
//! of a field or command is there; parsers, domain and app never do. Three kinds of switch:
//!
//! - **Data and command form**: normalised on read (a list or an old text), the command name chosen on send.
//! - **Behaviour not visible in the data**: one answer named after the behaviour (`gate_takes_first_of_multi_colour`);
//!   callers never ask for a version.
//! - **Transport workaround**: [`extra_queries_after`], called by the session for every status update, and
//!   [`moonraker::wrong_key_may_have_cost_the_trust`] while it introduces the display.
//!
//! Detection by field or command comes before a version number; a version only where the behaviour is invisible.
//! The raw JSON in the store stays as it came.
//!
//! # Anchoring and removal
//!
//! The projects publish the head of their main branch; tags are optional (Spoolman: release images only). Every
//! [`Switch`] names the main-branch commit that brought the change with its date, the first tag containing it (if
//! any) and the issue or pull request. A version comparison goes only against that first tag (Happy Hare reports the
//! installed release, a commit cannot be compared at runtime); until such a tag exists the switch needs a field or
//! command test.
//!
//! Supported is what reached the main branch within the last six months; for projects with tags at least the current
//! and the previous release. [`SUPPORT_CUTOFF`] is that date: move it at every Sailhand release (release checklist).
//! The test `no_switch_is_past_the_support_cutoff` lists every switch whose anchor is older, so it gets removed.

pub mod afc;
pub mod happy_hare;
pub mod moonraker;

use serde_json::Value;

use super::objects::ObjectStore;

/// Changes that reached the main branch of their project before this day are no longer supported (`YYYY-MM-DD`).
/// Moved at every Sailhand release: the release date minus six months.
pub const SUPPORT_CUTOFF: &str = "2026-06-22";

/// One place that treats an older form of a project differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Switch {
    pub project: &'static str,
    pub name: &'static str,
    /// The commit on the main branch that brought the change (short SHA).
    pub commit: &'static str,
    /// The date of that commit (`YYYY-MM-DD`).
    pub date: &'static str,
    /// The first tag that contains it; `None` while there is none.
    pub first_tag: Option<&'static str>,
    /// Issue or pull request that explains the change.
    pub upstream: &'static str,
}

/// Every switch of every project.
pub fn all_switches() -> Vec<Switch> {
    [happy_hare::SWITCHES, afc::SWITCHES, moonraker::SWITCHES].concat()
}

/// Parameters for `printer.objects.query` calls to make after a `notify_status_update`, for objects the status update
/// of an older project version leaves stale. Empty for current versions.
pub fn extra_queries_after(store: &ObjectStore, changes: &Value) -> Vec<Value> {
    happy_hare::extra_queries_after(store, changes).into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_switch_names_its_upstream_change() {
        for switch in all_switches() {
            let day: Vec<&str> = switch.date.split('-').collect();
            let well_formed = day.len() == 3 && day.iter().all(|part| part.chars().all(|c| c.is_ascii_digit()));
            assert!(well_formed, "{}: {} has no date as YYYY-MM-DD", switch.project, switch.name);
            assert!(!switch.commit.is_empty() && !switch.upstream.is_empty(), "{} lacks its anchor", switch.name);
        }
    }

    /// Fails once a switch is past the cutoff: remove it (and the form it handles), or move the cutoff on purpose.
    #[test]
    fn no_switch_is_past_the_support_cutoff() {
        let past: Vec<String> = all_switches()
            .iter()
            .filter(|switch| switch.date < SUPPORT_CUTOFF)
            .map(|switch| format!("{}: {} ({} {})", switch.project, switch.name, switch.commit, switch.date))
            .collect();
        assert!(past.is_empty(), "switches past SUPPORT_CUTOFF {SUPPORT_CUTOFF}, remove them:\n{}", past.join("\n"));
    }
}
