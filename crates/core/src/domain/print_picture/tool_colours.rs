//! The colour each tool prints with, by the same rule as the comparison on the print page
//! ([`crate::domain::filament_match`]).

use crate::color::Rgba;
use crate::domain::filament_match;
use crate::domain::machine_tree::Lane;
use crate::sources::PrinterStatus;
use crate::sources::klipper::Setup;
use crate::sources::moonraker_server::files::FileMetadata;

/// The highest tool a line of the print can name (`Line::tool`); a wrong number in the metadata must not make the list
/// endless.
const HIGHEST_TOOL: usize = u8::MAX as usize;

/// The colour a tool prints with, and who says so: the file's stands in while the printer names none, for example in an
/// outage of Spoolman, and says nothing about the filament that is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolColour {
    /// Of the spool or the gate the tool prints from.
    Loaded(Rgba),
    /// Of the file.
    Sliced(Rgba),
    /// Nobody names one.
    Unknown,
    /// The print does not use the tool.
    Unused,
}

impl ToolColour {
    pub(super) fn color(self) -> Option<Rgba> {
        match self {
            Self::Loaded(color) | Self::Sliced(color) => Some(color),
            Self::Unknown | Self::Unused => None,
        }
    }

    /// What holds after the printer said `now`: a spool that is only no longer known is still in.
    pub(super) fn followed_by(self, now: Self) -> Self {
        match (self, now) {
            (Self::Loaded(_), Self::Sliced(_) | Self::Unknown) => self,
            _ => now,
        }
    }
}

/// Per tool number the colour of the filament it prints with, else the one the file has for it. While the metadata does
/// not say which tools the print uses, all count.
pub fn tool_colours(
    metadata: Option<&FileMetadata>,
    status: &PrinterStatus,
    lanes: &[Lane],
    klipper: &Setup,
) -> Vec<ToolColour> {
    let file_colors = metadata.map(|metadata| metadata.filament_colors.clone()).unwrap_or_default();
    let called = metadata.map(|metadata| metadata.referenced_tools.as_slice()).unwrap_or_default();
    let mapped = lanes.iter().flat_map(|lane| &lane.tools);
    let highest = called.iter().chain(mapped).copied().filter(|tool| *tool <= HIGHEST_TOOL).max();
    let count = highest.map_or(0, |tool| tool + 1).max(file_colors.len());
    // Asks for every tool, so that one the metadata does not name as used has its colour too.
    let every_tool = FileMetadata {
        referenced_tools: (0..count).collect(),
        filament_colors: file_colors,
        ..FileMetadata::default()
    };
    let used = metadata.and_then(filament_match::tools_named_as_used);
    let is_used = |tool: usize| used.as_ref().is_none_or(|used| used.contains(&tool));
    filament_match::match_tools(&every_tool, status, lanes, klipper)
        .iter()
        .map(|found| {
            if !is_used(found.request.tool) {
                return ToolColour::Unused;
            }
            let supply = filament_match::tool_supply(found, status, lanes);
            let loaded = supply.and_then(|filament| filament.colors.first().copied()).map(ToolColour::Loaded);
            loaded.or(found.request.color.map(ToolColour::Sliced)).unwrap_or(ToolColour::Unknown)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::ToolColour::{Loaded, Sliced, Unknown, Unused};
    use super::*;
    use crate::domain::spools::lanes;
    use crate::sources::afc::{AfcLane, AfcStatus};
    use crate::sources::happy_hare::{GateAvailability, MmuGate, MmuStatus, SpoolmanMode};
    use crate::sources::spoolman::{Spool, SpoolmanState, test_spool};

    const RED: Rgba = [0xED, 0x1E, 0x79, 0xFF];
    const YELLOW: Rgba = [0xFF, 0xEB, 0x31, 0xFF];
    const BLUE: Rgba = [0x2E, 0xBD, 0xEF, 0xFF];
    /// What the files below ask for, tool by tool.
    const FILE: [Rgba; 2] = [[0x11, 0x11, 0x11, 0xFF], [0x22, 0x22, 0x22, 0xFF]];

    fn file() -> FileMetadata {
        FileMetadata { filament_colors: vec!["#111111".into(), "#222222".into()], ..FileMetadata::default() }
    }

    fn spool(id: u32, colors: &[Rgba]) -> Spool {
        Spool { colors: colors.to_vec(), ..test_spool(id, "PLA", 500.0, [0; 3]) }
    }

    fn spoolman(spools: &[Spool], active: Option<u32>) -> SpoolmanState {
        SpoolmanState {
            connected: true,
            active_spool_id: active,
            spools: spools.iter().map(|spool| (spool.id, spool.clone())).collect(),
            ..SpoolmanState::default()
        }
    }

    /// Happy Hare with a gate per colour; tool `t` prints from gate `tool_to_gate[t]`.
    fn happy_hare(gates: &[Option<Rgba>], tool_to_gate: &[usize]) -> PrinterStatus {
        let gates: Vec<MmuGate> = gates
            .iter()
            .enumerate()
            .map(|(index, color)| MmuGate {
                index,
                tools: (0..tool_to_gate.len()).filter(|tool| tool_to_gate[*tool] == index).collect(),
                color: *color,
                availability: GateAvailability::Available,
                ..MmuGate::default()
            })
            .collect();
        let mmu = MmuStatus {
            version: "4.2.0".into(),
            enabled: true,
            num_gates: gates.len(),
            tool_to_gate: tool_to_gate.to_vec(),
            gates,
            spoolman: SpoolmanMode::Push,
            ..MmuStatus::default()
        };
        PrinterStatus { mmu: Some(mmu), ..PrinterStatus::default() }
    }

    fn colours(metadata: Option<&FileMetadata>, status: &PrinterStatus, spoolman: &SpoolmanState) -> Vec<ToolColour> {
        tool_colours(metadata, status, &lanes(status, spoolman), &Setup::default())
    }

    #[test]
    fn with_happy_hare_a_tool_has_the_colour_of_its_gate() {
        let status = happy_hare(&[Some(RED), Some(YELLOW)], &[1, 0]);

        assert_eq!(colours(Some(&file()), &status, &SpoolmanState::default()), [Loaded(YELLOW), Loaded(RED)]);
    }

    #[test]
    fn tools_that_the_file_does_not_use_have_no_colour() {
        let status = happy_hare(&[Some(RED), Some(YELLOW), Some(BLUE)], &[2, 0, 1]);
        let weighed = FileMetadata { filament_weights: vec![0.0, 5.0], ..file() };
        let called = FileMetadata { referenced_tools: vec![0, 2], ..weighed.clone() };

        let none = SpoolmanState::default();
        assert_eq!(colours(Some(&weighed), &status, &none), [Unused, Loaded(RED), Unused]);
        assert_eq!(colours(Some(&called), &status, &none), [Loaded(BLUE), Unused, Loaded(YELLOW)]);
    }

    #[test]
    fn as_long_as_nobody_knows_the_used_tools_all_have_the_colour_of_their_gate() {
        let status = happy_hare(&[Some(RED), Some(YELLOW), Some(BLUE)], &[2, 0, 1]);
        let printer = [Loaded(BLUE), Loaded(RED), Loaded(YELLOW)];

        assert_eq!(colours(Some(&file()), &status, &SpoolmanState::default()), printer);
        assert_eq!(colours(None, &status, &SpoolmanState::default()), printer);
    }

    #[test]
    fn a_gate_without_a_colour_and_a_missing_gate_leave_it_to_the_file() {
        let status = happy_hare(&[None], &[0]);

        assert_eq!(colours(Some(&file()), &status, &SpoolmanState::default()), FILE.map(Sliced));
    }

    #[test]
    fn with_afc_a_tool_has_the_colour_of_the_lane_mapped_to_it() {
        let lane = |name: &str, tool: usize, color: Rgba| AfcLane {
            name: name.into(),
            extruder: "extruder".into(),
            tools: vec![tool],
            color: Some(color),
            filled: true,
            ..AfcLane::default()
        };
        let afc = AfcStatus { lanes: vec![lane("lane1", 1, RED), lane("lane2", 0, YELLOW)], ..AfcStatus::default() };
        let status = PrinterStatus { afc: Some(afc), ..PrinterStatus::default() };

        assert_eq!(colours(Some(&file()), &status, &SpoolmanState::default()), [Loaded(YELLOW), Loaded(RED)]);
    }

    #[test]
    fn without_a_changer_tool_0_has_the_colour_of_the_active_spool() {
        let spoolman = spoolman(&[spool(1, &[RED]), spool(2, &[YELLOW])], Some(2));

        let found = colours(Some(&file()), &PrinterStatus::default(), &spoolman);

        assert_eq!(found, [Loaded(YELLOW), Sliced(FILE[1])]);
    }

    /// `fetch_state` answers so: Moonraker still knows the active spool, but nobody its colour.
    #[test]
    fn without_a_connection_to_spoolman_the_colour_is_only_that_of_the_file() {
        let outage = SpoolmanState { connected: false, ..spoolman(&[], Some(2)) };

        assert_eq!(colours(Some(&file()), &PrinterStatus::default(), &outage), FILE.map(Sliced));
    }

    #[test]
    fn a_loaded_colour_only_gives_way_to_another_one_or_to_disuse() {
        for lost in [Sliced(RED), Unknown] {
            assert_eq!(Loaded(YELLOW).followed_by(lost), Loaded(YELLOW));
            assert_eq!(lost.followed_by(Loaded(YELLOW)), Loaded(YELLOW));
        }
        for news in [Loaded(RED), Unused] {
            assert_eq!(Loaded(YELLOW).followed_by(news), news);
        }
        assert_eq!(Sliced(RED).followed_by(Unknown), Unknown);
    }

    #[test]
    fn a_spool_of_several_colours_counts_by_its_first() {
        let spoolman = spoolman(&[spool(1, &[BLUE, RED])], Some(1));

        assert_eq!(colours(None, &PrinterStatus::default(), &spoolman), [Loaded(BLUE)]);
    }

    #[test]
    fn without_a_spool_the_colour_of_the_file_counts() {
        assert_eq!(colours(Some(&file()), &PrinterStatus::default(), &SpoolmanState::default()), FILE.map(Sliced));
    }

    #[test]
    fn without_spool_and_file_colour_there_is_none() {
        let without_colours = FileMetadata { referenced_tools: vec![2], ..FileMetadata::default() };

        let found = colours(Some(&without_colours), &PrinterStatus::default(), &SpoolmanState::default());

        assert_eq!(found, [Unused, Unused, Unknown]);
    }
}
