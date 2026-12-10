//! The head level of the Filament page: the heads of a tool changer with what the page needs of each, how a head that
//! is not mounted is brought to the carriage, and the deviations of the changer that are worth a line
//! (`docs/multi-tool.md`, D1). Only a printer with swappable heads has rows.

use super::machine_tree::{Lane, LaneId, MachineTree};
use crate::sources::klipper::{Setup, commands as klipper_commands};
use crate::sources::toolchanger::{self, ToolchangerStatus};
use crate::sources::{PrinterStatus, afc};

/// How a head that is not mounted gets to the carriage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickUp {
    /// The macro `T<n>` of the head, which has one lane.
    Macro(usize),
    /// `SELECT_TOOL` with the name of the head: the head has several `T<n>` (a unit of its own).
    Head,
}

/// What names a head on every screen: `T<n>`, which is unambiguous (a tool number belongs to one head: viesturz
/// `tool.py` reads it as a scalar, a duplicate is a config error); the section name for a head without a number.
pub fn head_label(name: &str, number: Option<usize>) -> String {
    number.map_or_else(|| name.to_owned(), |number| format!("T{number}"))
}

/// The section name as a second line under [`head_label`], only where it says something else.
pub fn head_subtitle(name: &str, number: Option<usize>) -> Option<String> {
    number.filter(|number| format!("T{number}") != name).map(|_| name.to_owned())
}

/// One head with what the page shows of it.
#[derive(Debug, Clone, PartialEq)]
pub struct HeadRow {
    /// The name of the section (`T1`, `left`), which commands take.
    pub name: String,
    /// The label to show: [`head_label`].
    pub label: String,
    /// The section name when it differs from the label: [`head_subtitle`].
    pub subtitle: Option<String>,
    /// The `T<n>` the head answers to.
    pub number: Option<usize>,
    /// The Klipper extruder of its nozzle; `None` for a head without one.
    pub extruder: Option<String>,
    /// The head is the one on the carriage (as far as the changer selected it).
    pub mounted: bool,
    /// The detection pins find this head on the carriage.
    pub detected: bool,
    /// Lanes on the nozzle: more than one is a unit of its own (Gates tab).
    pub lane_count: usize,
    /// The lane whose spool the head's card shows: the one in use, else the first.
    pub lane: Option<Lane>,
    /// `None` where no bare pick-up exists (AFC selects through a lane), the head has no number, or its number comes
    /// from a tool map and Klipper's command list lacks that `T<n>`.
    pub pick_up: Option<PickUp>,
}

/// The heads of the tree in order; empty without swappable heads. `lanes` are the lanes of the tree with their spools.
pub fn head_rows(setup: &Setup, tree: &MachineTree, status: &PrinterStatus, lanes: &[Lane]) -> Vec<HeadRow> {
    if !tree.has_swappable_heads() {
        return Vec::new();
    }
    let changer = status.toolchanger.as_ref();
    tree.carriages
        .iter()
        .flat_map(|carriage| &carriage.heads)
        .filter_map(|head| {
            let name = head.name.as_ref()?;
            let nozzle = head.nozzles.first();
            let own: Vec<&Lane> = lanes.iter().filter(|lane| lane.head.as_ref() == Some(name)).collect();
            let lane = own.iter().find(|lane| lane.active).or(own.first()).map(|lane| (*lane).clone());
            let changer_number = changer
                .and_then(|changer| changer.heads.iter().find(|tool| &tool.name == name))
                .and_then(|tool| tool.number);
            let number = changer_number.or_else(|| lane.as_ref().and_then(Lane::first_tool));
            let lane_count = nozzle.map_or(0, |nozzle| nozzle.lanes.len());
            let through_lane = own.iter().any(|lane| lane.name.is_some());
            let pick_up = match (lane_count, number) {
                _ if through_lane => None,
                (0 | 1, Some(number)) => {
                    // viesturz registers `T<n>` for a head with `tool_number` (`tool.py:150-163`); a number from a
                    // Happy Hare tool map has only a macro the user may remove (Happy Hare c096ee2
                    // `config/base/mmu_macro_vars.cfg:58-60`).
                    let macro_exists = changer_number.is_some() || setup.has_tool_command(number) != Some(false);
                    macro_exists.then_some(PickUp::Macro(number))
                }
                (2.., _) => Some(PickUp::Head),
                _ => None,
            };
            Some(HeadRow {
                name: name.clone(),
                label: head_label(name, number),
                subtitle: head_subtitle(name, number),
                number,
                extruder: nozzle.map(|nozzle| nozzle.extruder.clone()),
                mounted: head.active,
                detected: number.is_some() && changer.is_some_and(|changer| changer.detected == number),
                lane_count,
                lane,
                pick_up,
            })
        })
        .collect()
}

/// The head a lane feeds while that head is not on the carriage: what the lane needs the nozzle for (loading into it,
/// extruding) waits until the head is picked up (D8). `None` for a lane of the mounted head and of a fixed head.
pub fn docked_head<'a>(rows: &'a [HeadRow], lane: &Lane) -> Option<&'a HeadRow> {
    let name = lane.head.as_deref()?;
    rows.iter().find(|row| row.name == name && !row.mounted)
}

/// Loading the lane waits until its head is picked up: the lane feeds a docked head and is no AFC lane. AFC's own load
/// fetches the head first (AFC 9d18ca2 `AFC.py:1764-1766` → `AFC_Toolchanger.py:204-272`; the head that was mounted
/// keeps its filament, `AFC.py:2261-2301`), so an AFC lane loads while its head is docked.
pub fn load_waits_for_head(rows: &[HeadRow], lane: &Lane) -> bool {
    docked_head(rows, lane).is_some() && !matches!(lane.id(), Some(LaneId::Afc(_)))
}

/// Extruding with the extruder of a docked head, which stays in its dock (D8): what the lane dialog shows of it.
#[derive(Debug, Clone, PartialEq)]
pub struct DockedExtrude {
    /// The section name of the head, which [`Command::ExtrudeDockedHead`](crate::commands::Command) takes.
    pub head: String,
    /// The Klipper extruder of the head.
    pub extruder: String,
    /// The extruder is at its `min_extrude_temp` (`can_extrude`).
    pub hot: bool,
    /// The longest extrusion in mm Klipper takes of that extruder (`max_extrude_only_distance`).
    pub limit_mm: f64,
    /// The changer is `ready`.
    pub changer_ready: bool,
}

/// What the direct feed of a docked head on viesturz's tool changer or KTC-easy offers to extrude; `None` (hidden) for
/// every other lane, for a head without extruder, and where Klipper's command list lacks `ACTIVATE_EXTRUDER`. Neither
/// plugin reacts to that switch: viesturz 94756dfd has no handler for `extruder:activate_extruder`
/// (`toolchanger.py:46, 154-160`); the next `SELECT_TOOL` sets the extruder in `Tool.activate()` (`tool.py:165-179`).
/// A cold extruder, a changer that is not ready and a running print only disable it.
pub fn docked_extrude(setup: &Setup, status: &PrinterStatus, rows: &[HeadRow], lane: &Lane) -> Option<DockedExtrude> {
    if !matches!(lane.id(), Some(LaneId::Head(_))) {
        return None;
    }
    let changer = status.toolchanger.as_ref()?;
    let row = docked_head(rows, lane)?;
    changer.heads.iter().find(|tool| tool.name == row.name)?;
    let extruder = row.extruder.clone()?;
    if setup.has_command_list() && !setup.knows_command(klipper_commands::ACTIVATE_EXTRUDER) {
        return None;
    }
    let limits = status.extruder.limits_of(&extruder);
    Some(DockedExtrude {
        head: row.name.clone(),
        extruder,
        hot: limits.can_extrude,
        limit_mm: limits.extrude_limit(),
        changer_ready: changer.is_ready(),
    })
}

/// The head a lane feeds, where the machine has more than one head to tell apart (D8: the Tools rows name it); `None`
/// with one head or none and for a lane of a fixed head.
pub fn lane_head<'a>(rows: &'a [HeadRow], lane: &Lane) -> Option<&'a HeadRow> {
    if rows.len() < 2 {
        return None;
    }
    let name = lane.head.as_deref()?;
    rows.iter().find(|row| row.name == name)
}

/// The G-code that docks the mounted head, from the changer the heads come from (as in the tree: `toolchanger`, else
/// AFC's own); `None` where that changer has no such command. viesturz and KTC-easy register `UNSELECT_TOOL` only
/// without `require_tool_present`; AFC registers `AFC_UNSELECT_TOOL` with its tool changer. Both are looked up in
/// Klipper's command list.
pub fn drop_command(setup: &Setup, status: &PrinterStatus) -> Option<&'static str> {
    let heads_of_toolchanger = status.toolchanger.as_ref().is_some_and(|changer| !changer.heads.is_empty());
    let heads_of_afc = status.afc.as_ref().is_some_and(|afc| !afc.heads.is_empty());
    if heads_of_toolchanger {
        setup.has_unselect_tool.then_some(toolchanger::commands::DROP)
    } else if heads_of_afc {
        setup.has_afc_unselect_tool.then_some(afc::DROP_HEAD)
    } else {
        None
    }
}

/// A deviation of the tool changer, one line under the tabs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangerNote {
    /// Not initialised yet; the button initialises.
    Uninitialized,
    /// In error (the text is only in the console); the button recovers.
    Error,
    /// The changer selected one head, the detection finds another (labels, `T<n>`).
    Mismatch { selected: String, detected: String },
    /// Klipper moves another extruder than the mounted head's (a docked extrusion failed halfway); the button
    /// activates `extruder` again. `mounted` is the head's label (`T<n>`).
    ExtruderMismatch { mounted: String, extruder: String },
}

/// The deviation of the tool changer (viesturz, KTC-easy), if it has one; nothing while it works as it should (also
/// while it initialises or changes, or while it is uninitialised but initialises itself at the next selection). The
/// state of the changer comes before the extruder Klipper moves.
pub fn changer_note(status: &PrinterStatus) -> Option<ChangerNote> {
    let changer = status.toolchanger.as_ref()?;
    state_note(changer).or_else(|| extruder_mismatch(changer, status.extruder.active.as_deref()?))
}

fn state_note(changer: &ToolchangerStatus) -> Option<ChangerNote> {
    match changer.status.as_str() {
        // With `initialize_on: first-use` the next selection initialises by itself, so nothing would fail.
        "uninitialized" if !changer.initializes_on_first_use() => Some(ChangerNote::Uninitialized),
        "error" => Some(ChangerNote::Error),
        // While it changes heads the two differ for a moment, which is not a deviation.
        "ready" => match (changer.selected, changer.detected) {
            (Some(selected), Some(detected)) if selected != detected => {
                Some(ChangerNote::Mismatch { selected: format!("T{selected}"), detected: format!("T{detected}") })
            }
            _ => None,
        },
        _ => None,
    }
}

/// `active` (`toolhead.extruder`) differs from the extruder of the mounted head while the changer is ready.
fn extruder_mismatch(changer: &ToolchangerStatus, active: &str) -> Option<ChangerNote> {
    if !changer.is_ready() {
        return None;
    }
    let mounted = changer.heads.iter().find(|head| head.active)?;
    let extruder = mounted.extruder.as_deref()?;
    (extruder != active).then(|| ChangerNote::ExtruderMismatch {
        mounted: head_label(&mounted.name, mounted.number),
        extruder: extruder.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::klipper::ExtruderLimits;
    use crate::sources::toolchanger::ToolHead;

    fn head(name: &str, number: usize, active: bool) -> ToolHead {
        ToolHead {
            name: name.into(),
            number: Some(number),
            extruder: Some(format!("extruder{number}")),
            fan: None,
            active,
        }
    }

    fn changer(status: &str, selected: Option<usize>, detected: Option<usize>) -> ToolchangerStatus {
        ToolchangerStatus {
            status: status.into(),
            heads: vec![head("T0", 0, selected == Some(0)), head("T1", 1, selected == Some(1))],
            selected,
            detected,
            initialize_on: "home".into(),
        }
    }

    fn rows(changer: ToolchangerStatus) -> Vec<HeadRow> {
        let status = PrinterStatus { toolchanger: Some(changer), ..PrinterStatus::default() };
        let tree = MachineTree::build(&status);
        let lanes = tree.lanes(&Default::default());
        head_rows(&Setup::default(), &tree, &status, &lanes)
    }

    /// The note of `changer` while Klipper reports no active extruder.
    fn note(changer: ToolchangerStatus) -> Option<ChangerNote> {
        changer_note(&PrinterStatus { toolchanger: Some(changer), ..PrinterStatus::default() })
    }

    /// T0 mounted, T1 docked; `toolhead.extruder` is `active`, T1's extruder (`extruder1`) is `hot`.
    fn changer_status(state: &str, active: &str, hot: bool) -> PrinterStatus {
        let mut status = PrinterStatus { toolchanger: Some(changer(state, Some(0), None)), ..PrinterStatus::default() };
        status.extruder.active = Some(active.into());
        let limits = ExtruderLimits { can_extrude: hot, max_extrude_only_mm: Some(120.0) };
        status.extruder.extruders.insert("extruder1".into(), limits);
        status
    }

    /// The rows and lanes of `status`.
    fn tree_of(status: &PrinterStatus) -> (Vec<HeadRow>, Vec<Lane>) {
        let tree = MachineTree::build(status);
        let lanes = tree.lanes(&Default::default());
        (head_rows(&Setup::default(), &tree, status, &lanes), lanes)
    }

    fn listing(commands: &[&str]) -> Setup {
        Setup {
            tool_commands: Some(Vec::new()),
            known_commands: commands.iter().map(|command| (*command).to_owned()).collect(),
            ..Setup::default()
        }
    }

    #[test]
    fn a_pick_up_by_a_number_of_a_tool_map_needs_klipper_to_list_that_macro() {
        let mut unnumbered = changer("ready", Some(0), None);
        unnumbered.heads[1].number = None;
        let status = PrinterStatus { toolchanger: Some(unnumbered), ..PrinterStatus::default() };
        let tree = MachineTree::build(&status);
        let mut lanes = tree.lanes(&Default::default());
        lanes[1].tools = vec![3];
        let pick_up = |setup: &Setup| head_rows(setup, &tree, &status, &lanes)[1].pick_up;

        assert_eq!(pick_up(&Setup::default()), Some(PickUp::Macro(3)), "without the list nothing is ruled out");
        assert_eq!(pick_up(&Setup::with_tool_commands(&[3])), Some(PickUp::Macro(3)));
        assert_eq!(pick_up(&Setup::with_tool_commands(&[0, 1])), None);
        // The changer's own number has its `T<n>` from the plugin, listed or not.
        let status = PrinterStatus { toolchanger: Some(changer("ready", Some(0), None)), ..PrinterStatus::default() };
        let tree = MachineTree::build(&status);
        let without_t1 = head_rows(&Setup::with_tool_commands(&[0]), &tree, &status, &tree.lanes(&Default::default()));
        assert_eq!(without_t1[1].pick_up, Some(PickUp::Macro(1)));
    }

    #[test]
    fn loading_waits_for_a_docked_head_except_through_an_afc_lane() {
        let (rows, lanes) = tree_of(&changer_status("ready", "extruder0", true));
        let afc_lane = Lane { name: Some("lane3".into()), ..lanes[1].clone() };

        assert!(load_waits_for_head(&rows, &lanes[1]), "the direct feed of a docked head");
        assert!(!load_waits_for_head(&rows, &afc_lane), "AFC picks the head up itself");
        assert!(!load_waits_for_head(&rows, &lanes[0]), "T0 is mounted");
    }

    #[test]
    fn a_docked_head_of_the_tool_changer_extrudes_where_klipper_has_activate_extruder() {
        let status = changer_status("changing", "extruder0", false);
        let (rows, lanes) = tree_of(&status);
        let offer = |setup: &Setup, lane: &Lane| docked_extrude(setup, &status, &rows, lane);

        let expected = DockedExtrude {
            head: "T1".into(),
            extruder: "extruder1".into(),
            hot: false,
            limit_mm: 120.0,
            changer_ready: false,
        };
        assert_eq!(offer(&Setup::default(), &lanes[1]), Some(expected.clone()), "without the list it is assumed");
        assert_eq!(offer(&listing(&["ACTIVATE_EXTRUDER"]), &lanes[1]), Some(expected));
        assert_eq!(offer(&listing(&["SELECT_TOOL"]), &lanes[1]), None);
        assert_eq!(offer(&Setup::default(), &lanes[0]), None, "T0 is mounted");
        let gate = Lane { gate: Some(0), ..lanes[1].clone() };
        let afc_lane = Lane { name: Some("lane3".into()), ..lanes[1].clone() };
        assert_eq!(offer(&Setup::default(), &gate), None, "a Happy Hare gate");
        assert_eq!(offer(&Setup::default(), &afc_lane), None, "an AFC lane");

        let ready = changer_status("ready", "extruder0", true);
        let (rows, lanes) = tree_of(&ready);
        let shown = docked_extrude(&Setup::default(), &ready, &rows, &lanes[1]).unwrap();
        assert!(shown.hot && shown.changer_ready);
    }

    #[test]
    fn a_docked_head_without_extruder_or_of_afc_has_no_docked_extrusion() {
        let mut status = changer_status("ready", "extruder0", true);
        status.toolchanger.as_mut().unwrap().heads[1].extruder = None;
        let (rows, lanes) = tree_of(&status);
        // A head without extruder has no nozzle and so no lane of its own; one that names it is not offered either.
        let named = Lane { head: Some("T1".into()), ..lanes[0].clone() };
        assert_eq!(rows[1].extruder, None);
        assert_eq!(docked_extrude(&Setup::default(), &status, &rows, &named), None);

        let afc_heads = afc::AfcStatus {
            heads: vec![
                afc::AfcHead { name: "e0".into(), extruder: "extruder".into(), mounted: true },
                afc::AfcHead { name: "e1".into(), extruder: "extruder1".into(), mounted: false },
            ],
            ..afc::AfcStatus::default()
        };
        let afc_changer = PrinterStatus { afc: Some(afc_heads), ..PrinterStatus::default() };
        let (rows, lanes) = tree_of(&afc_changer);
        assert!(lanes.iter().all(|lane| docked_extrude(&Setup::default(), &afc_changer, &rows, lane).is_none()));
    }

    #[test]
    fn another_active_extruder_than_the_mounted_heads_is_a_note_after_the_changers_own() {
        let mismatch = ChangerNote::ExtruderMismatch { mounted: "T0".into(), extruder: "extruder0".into() };

        assert_eq!(changer_note(&changer_status("ready", "extruder1", true)), Some(mismatch));
        assert_eq!(changer_note(&changer_status("ready", "extruder0", true)), None);
        assert_eq!(changer_note(&changer_status("changing", "extruder1", true)), None, "only while ready");
        assert_eq!(changer_note(&changer_status("error", "extruder1", true)), Some(ChangerNote::Error));
        let mut detected_elsewhere = changer_status("ready", "extruder1", true);
        detected_elsewhere.toolchanger.as_mut().unwrap().detected = Some(1);
        assert_eq!(
            changer_note(&detected_elsewhere),
            Some(ChangerNote::Mismatch { selected: "T0".into(), detected: "T1".into() })
        );
        let mut without_extruder = changer_status("ready", "extruder1", true);
        without_extruder.toolchanger.as_mut().unwrap().heads[0].extruder = None;
        assert_eq!(changer_note(&without_extruder), None, "a mounted head without extruder");
        let mut unknown = changer_status("ready", "extruder1", true);
        unknown.extruder.active = None;
        assert_eq!(changer_note(&unknown), None, "toolhead.extruder not reported");
        assert_eq!(changer_note(&PrinterStatus::default()), None);
    }

    #[test]
    fn a_head_with_one_lane_is_picked_up_by_its_macro_and_the_mounted_one_by_nothing_special() {
        let rows = rows(changer("ready", Some(0), None));
        assert_eq!(rows.len(), 2);
        assert!(rows[0].mounted && !rows[1].mounted);
        assert_eq!(rows[1].pick_up, Some(PickUp::Macro(1)));
        assert_eq!(rows[1].extruder.as_deref(), Some("extruder1"));
        assert_eq!(rows[1].lane_count, 1);
    }

    #[test]
    fn a_head_is_labelled_by_its_number_and_named_below_only_where_that_differs() {
        assert_eq!((head_label("T1", Some(1)), head_subtitle("T1", Some(1))), ("T1".into(), None));
        assert_eq!((head_label("left", Some(1)), head_subtitle("left", Some(1))), ("T1".into(), Some("left".into())));
        assert_eq!((head_label("left", None), head_subtitle("left", None)), ("left".into(), None));
        // A name that only looks like another number is still shown.
        assert_eq!(head_subtitle("T2", Some(1)), Some("T2".into()));
    }

    #[test]
    fn a_head_is_detected_only_with_the_detection_pointing_at_it() {
        let rows = rows(changer("ready", Some(0), Some(1)));
        assert!(!rows[0].detected && rows[1].detected);
        let without = self::rows(changer("ready", Some(0), None));
        assert!(without.iter().all(|row| !row.detected));
    }

    #[test]
    fn a_lane_waits_for_its_head_only_while_that_head_is_docked() {
        let rows = rows(changer("ready", Some(0), None));
        let status = PrinterStatus { toolchanger: Some(changer("ready", Some(0), None)), ..PrinterStatus::default() };
        let lanes = MachineTree::build(&status).lanes(&Default::default());

        assert!(docked_head(&rows, &lanes[0]).is_none(), "T0 is mounted");
        assert_eq!(docked_head(&rows, &lanes[1]).map(|row| row.label.as_str()), Some("T1"));
        let fixed = MachineTree::default().lanes(&Default::default());
        assert!(docked_head(&rows, &fixed[0]).is_none(), "a fixed head is never docked");
    }

    #[test]
    fn a_lane_names_its_head_only_where_there_are_several() {
        let rows = rows(changer("ready", Some(0), None));
        let status = PrinterStatus { toolchanger: Some(changer("ready", Some(0), None)), ..PrinterStatus::default() };
        let lanes = MachineTree::build(&status).lanes(&Default::default());

        assert_eq!(lane_head(&rows, &lanes[0]).map(|row| row.label.as_str()), Some("T0"), "mounted heads count too");
        assert_eq!(lane_head(&rows, &lanes[1]).map(|row| row.label.as_str()), Some("T1"));
        assert!(lane_head(&rows[..1], &lanes[0]).is_none(), "one head needs no name");
        let fixed = MachineTree::default().lanes(&Default::default());
        assert!(lane_head(&rows, &fixed[0]).is_none(), "a fixed head is no swappable head");
    }

    #[test]
    fn a_printer_without_swappable_heads_has_no_rows() {
        let status = PrinterStatus::default();
        let tree = MachineTree::build(&status);
        assert!(head_rows(&Setup::default(), &tree, &status, &tree.lanes(&Default::default())).is_empty());
    }

    #[test]
    fn the_changer_names_its_deviations_but_not_its_work() {
        assert_eq!(note(changer("uninitialized", None, None)), Some(ChangerNote::Uninitialized));
        assert_eq!(note(changer("error", Some(0), None)), Some(ChangerNote::Error));
        assert_eq!(
            note(changer("ready", Some(0), Some(1))),
            Some(ChangerNote::Mismatch { selected: "T0".into(), detected: "T1".into() })
        );
        assert_eq!(note(changer("ready", Some(1), Some(1))), None);
        assert_eq!(note(changer("ready", Some(1), None)), None);
        assert_eq!(note(changer("changing", Some(0), Some(1))), None);
        assert_eq!(note(changer("initializing", None, None)), None);
    }

    #[test]
    fn an_uninitialized_changer_is_no_deviation_where_the_next_selection_initializes_it() {
        for (initialize_on, expected) in [
            ("first-use", None),
            ("", None),
            ("home", Some(ChangerNote::Uninitialized)),
            ("manual", Some(ChangerNote::Uninitialized)),
        ] {
            let changer =
                ToolchangerStatus { initialize_on: initialize_on.into(), ..changer("uninitialized", None, None) };
            assert_eq!(note(changer), expected, "initialize_on {initialize_on:?}");
        }
    }

    #[test]
    fn the_head_is_dropped_by_the_changer_it_comes_from_where_klipper_lists_the_command() {
        let both = Setup { has_unselect_tool: true, has_afc_unselect_tool: true, ..Setup::default() };
        let toolchanger =
            PrinterStatus { toolchanger: Some(changer("ready", Some(0), None)), ..PrinterStatus::default() };
        let afc_heads = afc::AfcStatus {
            heads: vec![afc::AfcHead { name: "e0".into(), extruder: "extruder".into(), mounted: true }],
            ..afc::AfcStatus::default()
        };
        let afc_changer = PrinterStatus { afc: Some(afc_heads.clone()), ..PrinterStatus::default() };
        // With viesturz's object beside AFC the heads come from viesturz, so its command docks them.
        let afc_with_toolchanger = PrinterStatus { afc: Some(afc_heads), ..toolchanger.clone() };

        assert_eq!(drop_command(&both, &toolchanger), Some("UNSELECT_TOOL"));
        assert_eq!(drop_command(&both, &afc_changer), Some("AFC_UNSELECT_TOOL"));
        assert_eq!(drop_command(&both, &afc_with_toolchanger), Some("UNSELECT_TOOL"));
        assert_eq!(drop_command(&Setup::default(), &toolchanger), None);
        assert_eq!(drop_command(&Setup::default(), &afc_changer), None);
        assert_eq!(drop_command(&both, &PrinterStatus::default()), None);
        let box_turtle = PrinterStatus { afc: Some(afc::AfcStatus::default()), ..PrinterStatus::default() };
        assert_eq!(drop_command(&both, &box_turtle), None);
    }
}
