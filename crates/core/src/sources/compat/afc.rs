//! AFC forms before the newest one; see [`super`] for the rule.

use serde_json::Value;

use super::Switch;
use crate::sources::klipper::Setup;

pub const SWITCHES: &[Switch] = &[
    Switch {
        project: "AFC",
        name: "lane map as a list",
        commit: "e0dd6ad479a0",
        date: "2026-08-16",
        first_tag: Some("v1.3.0"),
        upstream: "PR #832",
    },
    Switch {
        project: "AFC",
        name: "AFC_RESET_MAPPING replaces RESET_AFC_MAPPING",
        commit: "e0dd6ad479a0",
        date: "2026-08-16",
        first_tag: Some("v1.3.0"),
        upstream: "PR #832",
    },
];

/// The command that resets the tool map (`AFC_RESET_MAPPING`, `AFC_spool.py` L138, L1893-1910 at main dd4adc8;
/// CHANGELOG.md L337 renamed it in PR #832).
pub const RESET_MAPPING: &str = "AFC_RESET_MAPPING";
/// Its name before (`AFC_spool.py` L527-566 at 5ea84ea).
pub const OLD_RESET_MAPPING: &str = "RESET_AFC_MAPPING";

/// The tools of a lane's `map`. AFC since 1.3.0 (PR #832, 2026-08-16) reports a list, several with multiple mapping and `[]` before
/// `PREP` assigns one (`AFC_lane.py` L169-172, L2637 at main dd4adc8; `AFC_functions.py` L393-440); older AFC a single
/// text such as `T4`. Entries other than `T<n>` (AFC's placeholder `NONE`, `AFC_spool.py` L849-851) are skipped.
pub fn read_tools(lane: &Value) -> Vec<usize> {
    let tool = |entry: &str| entry.strip_prefix('T').and_then(|number| number.parse().ok());
    match lane.get("map") {
        Some(Value::Array(entries)) => entries.iter().filter_map(Value::as_str).filter_map(tool).collect(),
        Some(Value::String(entry)) => tool(entry).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// The command that goes back to the tool map of the configuration, under the name Klipper lists: [`RESET_MAPPING`],
/// else the older name; without Klipper's command list the current name; `None` where the list has neither.
pub fn reset_tool_map_command(klipper: &Setup) -> Option<&'static str> {
    if !klipper.has_command_list() || klipper.knows_command(RESET_MAPPING) {
        Some(RESET_MAPPING)
    } else {
        klipper.knows_command(OLD_RESET_MAPPING).then_some(OLD_RESET_MAPPING)
    }
}
