//! Happy Hare forms before the newest one; see [`super`] for the rule.
//!
//! Happy Hare reports only its installed release (`mmu_machine.happy_hare_version`), so a switch the data cannot show
//! compares `major.minor` against the first release that has the change.

pub mod stale_gate_map;

use serde_json::Value;

use super::Switch;
use crate::sourced::Sourced;
use crate::sources::happy_hare::{ORIGIN_SYNC_FEEDBACK, ORIGIN_SYNC_FEEDBACK_CALIBRATED, read_progress};
use crate::sources::objects::ObjectStore;

pub const SWITCHES: &[Switch] = &[
    Switch {
        project: "Happy Hare",
        name: "gate takes the first colour of a multi-colour spool",
        commit: "5c9c5203b31b",
        date: "2026-12-01",
        first_tag: Some("v4.3.0"),
        upstream: "PR #1635",
    },
    Switch {
        project: "Happy Hare",
        name: "standalone bypass uses unit 0",
        commit: "666e071faa1c",
        date: "2026-12-19",
        first_tag: Some("v4.3.0"),
        upstream: "PR #1714",
    },
    Switch {
        project: "Happy Hare",
        name: "stale gate map: cleared gate fields are published",
        commit: "fe1f008916a2",
        date: "2026-11-19",
        first_tag: Some("v4.3.0"),
        upstream: "issue #1495, PR #1533",
    },
    Switch {
        project: "Happy Hare",
        name: "filament_position_live",
        commit: "c04e8f27d54a",
        date: "2026-11-25",
        first_tag: Some("v4.3.0"),
        upstream: "PR #1601",
    },
    Switch {
        project: "Happy Hare",
        name: "sync_feedback_flow_rate_calibrated",
        commit: "7fc8ad7174fe",
        date: "2026-11-23",
        first_tag: Some("v4.3.0"),
        upstream: "PR #1559",
    },
    Switch {
        project: "Happy Hare",
        name: "bowden_progress counts down on an unload without encoder",
        commit: "ed7bf4e46a94",
        date: "2026-12-27",
        first_tag: Some("v4.3.1"),
        upstream: "PR #1745",
    },
];

/// Oldest Happy Hare the project supports; older versions report different fields.
const MIN_VERSION: (u32, u32) = (4, 1);
/// First release that gives a gate the first colour of a multi-colour spool (`mmu_server.py` v4.3.0 L1255-1257).
const MULTI_COLOUR_FIRST_SINCE: (u32, u32) = (4, 3);
/// First release that puts a bypass no unit owns on unit 0 (`mmu_machine.py` v4.3.0 L179-186).
const STANDALONE_BYPASS_ON_FIRST_UNIT_SINCE: (u32, u32) = (4, 3);

/// `major.minor` of a version such as `4.1.0` or `v4.10`.
fn parse_version(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.trim().trim_start_matches('v').split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

fn is_at_least(version: &str, major_minor: (u32, u32)) -> bool {
    parse_version(version).is_some_and(|version| version >= major_minor)
}

/// Happy Hare 4.1 or newer; the rest of the model relies on its field names.
pub fn is_supported(version: &str) -> bool {
    is_at_least(version, MIN_VERSION)
}

/// A gate holding a multi-colour spool gets its first colour (PR #1635); before 4.3 it took only `color_hex`, which
/// Spoolman leaves empty for such a spool, and the gate stayed without.
pub fn gate_takes_first_of_multi_colour(version: &str) -> bool {
    is_at_least(version, MULTI_COLOUR_FIRST_SINCE)
}

/// A bypass without an owner unit uses unit 0 for its drive, toolhead and sensors (PR #1714).
pub fn standalone_bypass_uses_first_unit(version: &str) -> bool {
    is_at_least(version, STANDALONE_BYPASS_ON_FIRST_UNIT_SINCE)
}

/// The estimated flow rate: `sync_feedback_flow_rate_calibrated` (4.3.0, PR #1559) rates the flow against the
/// calibrated gear rd, so slip the autotune learned at the start still shows, and is not capped at 100. Older versions
/// lack it and versions without a proportional sensor report `null`; then `sync_feedback_flow_rate` stands in.
pub fn read_estimated_flow_rate(mmu: &Value) -> Option<Sourced<f64>> {
    let field = |name: &str, origin| mmu.get(name).and_then(Value::as_f64).map(|rate| Sourced::estimated(rate, origin));
    field("sync_feedback_flow_rate_calibrated", ORIGIN_SYNC_FEEDBACK_CALIBRATED)
        .or_else(|| field("sync_feedback_flow_rate", ORIGIN_SYNC_FEEDBACK))
}

/// Where the filament has got to in mm: `filament_position_live` (4.3.0, PR #1601) follows the move under way and holds
/// where the last MMU command ended (`mmu_controller.py` v4.3.0 L951). Older versions lack it; then the commanded
/// position `filament_position` stands in, which is already the end of a move while it runs.
pub fn read_live_filament_position(mmu: &Value) -> f64 {
    let field = |name: &str| mmu.get(name).and_then(Value::as_f64);
    field("filament_position_live").or_else(|| field("filament_position")).unwrap_or_default()
}

/// Where the filament is in the bowden, 0 at the gate to 1 at the extruder. Before 4.3.1 (PR #1745) an unload without
/// encoder counted up from 0 instead of down from 100, so that value is left out. `extruder_progress` came with the fix
/// and tells the versions apart.
pub fn read_bowden_progress(mmu: &Value) -> Option<f64> {
    let is_fixed = mmu.get("extruder_progress").is_some();
    let has_encoder = mmu.get("encoder").is_some_and(Value::is_object);
    let unloads = mmu.get("filament_direction").and_then(Value::as_i64) == Some(-1);
    if unloads && !has_encoder && !is_fixed {
        return None;
    }
    read_progress(mmu, "bowden_progress")
}

/// The query for gate map fields an older Happy Hare changed in place, if the update may hide them.
pub fn extra_queries_after(store: &ObjectStore, changes: &Value) -> Option<Value> {
    let version = store.object("mmu_machine").and_then(|machine| machine.get("happy_hare_version"));
    stale_gate_map::query_after(changes, version.and_then(Value::as_str).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_major_and_minor() {
        assert!(is_supported("4.1.0") && is_supported("v4.10") && !is_supported("4.0.9") && !is_supported(""));
        assert!(gate_takes_first_of_multi_colour("4.3.0") && !gate_takes_first_of_multi_colour("4.2.1"));
        assert!(standalone_bypass_uses_first_unit("4.3.0") && !standalone_bypass_uses_first_unit("unknown"));
    }

    #[test]
    fn a_bowden_unload_without_encoder_has_no_progress_before_4_3_1() {
        use serde_json::json;
        let unload = json!({ "bowden_progress": 20, "filament_direction": -1, "encoder": null });
        let with = |name: &str, value: Value| {
            let mut mmu = unload.clone();
            mmu[name] = value;
            read_bowden_progress(&mmu)
        };

        assert_eq!(read_bowden_progress(&unload), None);
        assert_eq!(with("filament_direction", json!(1)), Some(0.2));
        assert_eq!(with("encoder", json!({ "enabled": true })), Some(0.2));
        assert_eq!(with("extruder_progress", json!(-1)), Some(0.2));
    }

    #[test]
    fn the_live_position_falls_back_to_the_commanded_one_before_4_3() {
        use serde_json::json;
        let current = json!({ "filament_position": 1712.4, "filament_position_live": 412.65 });
        let before_4_3 = json!({ "filament_position": 1712.4 });

        assert_eq!(read_live_filament_position(&current), 412.65);
        assert_eq!(read_live_filament_position(&before_4_3), 1712.4);
        assert_eq!(read_live_filament_position(&json!({})), 0.0);
    }
}
