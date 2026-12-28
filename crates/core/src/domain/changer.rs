//! What the Changer page shows of AFC (`docs/multi-tool.md`, D7): its tool map on Tools and its service on Service.
//! Happy Hare keeps its own tabs; the tool changer's state card comes from `toolchanger` (see [`super::heads`]).

use crate::sources::PrinterStatus;
use crate::sources::afc::{HubReturn, ToolLane};
use crate::sources::compat::afc as afc_compat;
use crate::sources::klipper::Setup;

/// What the Service tab offers for AFC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AfcService {
    /// `current_state` of AFC (`Idle`, `Error`, `ToolSwap`, …; `AFC.py` L57-68).
    pub state: String,
    /// AFC is in its error state (`error_state`); "Clear error" sends `RESET_FAILURE`, which clears it and sets AFC
    /// idle without resuming a print (`AFC_error.py` L172-195).
    pub error: bool,
    /// Quiet mode is on (`quiet_mode`); "Quiet mode" sends `AFC_QUIET_MODE ENABLE=`.
    pub quiet_mode: bool,
    /// The virtual bypass switch, where AFC has one: `Some(state)` from `bypass_state`; "Bypass" sends
    /// `SET_FILAMENT_SENSOR SENSOR=virtual_bypass ENABLE=`. A hardware `bypass` sensor is a filament sensor instead.
    pub virtual_bypass: Option<bool>,
    /// The lanes "Back to hub" (`AFC_LANE_RESET`) can pull back, each with what AFC would refuse now.
    pub hub_returns: Vec<HubReturn>,
}

/// The tools of AFC with their lanes for the Tools tab (`SET_MAP`, `AFC_RESET_MAPPING`); empty without AFC or while
/// Happy Hare has the say, whose own tool map the tab shows then (the same rule as [`Command::ResetToolMap`]).
///
/// [`Command::ResetToolMap`]: crate::Command::ResetToolMap
pub fn afc_tool_map(status: &PrinterStatus) -> Vec<ToolLane> {
    if status.happy_hare().is_some() {
        return Vec::new();
    }
    status.afc.as_ref().map_or_default(|afc| afc.tool_lanes())
}

/// The service of AFC; `None` without AFC.
pub fn afc_service(status: &PrinterStatus) -> Option<AfcService> {
    let afc = status.afc.as_ref()?;
    Some(AfcService {
        state: afc.state.clone(),
        error: afc.error,
        quiet_mode: afc.quiet_mode,
        virtual_bypass: afc.virtual_bypass,
        hub_returns: afc.hub_returns(),
    })
}

/// AFC's command that goes back to the tool map of the configuration is there, under its new or its old name.
pub fn can_reset_tool_map(setup: &Setup) -> bool {
    afc_compat::reset_tool_map_command(setup).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::afc::{AfcHub, AfcLane, AfcStatus};
    use crate::sources::happy_hare::MmuStatus;

    fn lane(name: &str, tool: Option<usize>, hub: Option<&str>, load: Option<bool>) -> AfcLane {
        AfcLane {
            name: name.into(),
            unit: "Turtle_1".into(),
            tools: tool.into_iter().collect(),
            hub: hub.map(str::to_owned),
            load,
            ..AfcLane::default()
        }
    }

    /// A Box Turtle with a hub switch: lane1 and lane2 hold filament, lane3 is empty, lane4 has no load pin; the
    /// head of AFC's tool changer `e0` loads straight (`hub: direct`).
    fn afc(current_load: Option<&str>, hub_switch: Option<bool>) -> PrinterStatus {
        PrinterStatus {
            afc: Some(AfcStatus {
                state: "Error".into(),
                error: true,
                quiet_mode: true,
                virtual_bypass: Some(false),
                current_load: current_load.map(str::to_owned),
                lanes: vec![
                    lane("lane2", Some(1), Some("Turtle_1"), Some(true)),
                    lane("lane1", Some(0), Some("Turtle_1"), Some(true)),
                    lane("lane3", Some(2), Some("Turtle_1"), Some(false)),
                    lane("lane4", None, Some("Turtle_1"), None),
                    lane("e0", Some(4), None, None),
                ],
                hubs: vec![AfcHub { name: "Turtle_1".into(), switch: hub_switch }],
                ..AfcStatus::default()
            }),
            ..PrinterStatus::default()
        }
    }

    fn returns(status: &PrinterStatus) -> Vec<HubReturn> {
        afc_service(status).unwrap().hub_returns
    }

    #[test]
    fn the_tool_map_lists_each_mapped_lane_by_tool() {
        let map = afc_tool_map(&afc(None, Some(true)));

        let pairs: Vec<(usize, &str)> = map.iter().map(|entry| (entry.tool, entry.lane.as_str())).collect();
        assert_eq!(pairs, [(0, "lane1"), (1, "lane2"), (2, "lane3"), (4, "e0")]);
    }

    #[test]
    fn happy_hare_in_charge_or_no_afc_has_no_afc_tool_map() {
        let mmu = MmuStatus { version: "4.1.0".into(), enabled: true, ..MmuStatus::default() };
        let both = PrinterStatus { mmu: Some(mmu), ..afc(None, Some(true)) };
        assert!(afc_tool_map(&both).is_empty());
        assert!(afc_tool_map(&PrinterStatus::default()).is_empty());
        assert_eq!(afc_service(&PrinterStatus::default()), None);
    }

    #[test]
    fn back_to_hub_offers_lanes_with_filament_at_their_hub_and_says_what_afc_refuses() {
        // The hub sees filament and the toolhead is empty: every lane with filament can go back.
        let free = returns(&afc(None, Some(true)));
        assert_eq!(free.iter().map(|entry| entry.lane.as_str()).collect::<Vec<_>>(), ["lane2", "lane1", "lane4"]);
        assert!(free.iter().all(|entry| !entry.hub_clear && entry.tool_loaded.is_none()));

        // A loaded toolhead is named, but does not count as a clear hub.
        let tool_loaded = returns(&afc(Some("lane2"), Some(true)));
        assert!(tool_loaded.iter().all(|entry| !entry.hub_clear && entry.tool_loaded.as_deref() == Some("lane2")));

        assert!(returns(&afc(None, Some(false))).iter().all(|entry| entry.hub_clear));

        // A virtual hub has no switch of its own; AFC decides from the lanes' load switches.
        assert!(returns(&afc(None, None)).iter().all(|entry| !entry.hub_clear));
    }

    #[test]
    fn the_service_carries_the_error_state() {
        let service = afc_service(&afc(None, Some(true))).unwrap();
        assert!(service.error);
        assert_eq!(service.state, "Error");
        assert!(service.quiet_mode);
        assert_eq!(service.virtual_bypass, Some(false));
    }
}
