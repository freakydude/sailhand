//! The filaments on the print page as one list of tiles, whatever the printer has: before the print each tool of the
//! file against what it prints with, afterwards the lanes of the machine or the one spool at the extruder.

use crate::items::{NO_ROW, SPOOL_PICK_ACTIVE, SPOOL_PICK_NONE, spool_colors};
use crate::{MmuGateItem, PrintLane, ToolMatchItem, format, view};
use sailhand_core::domain::filament_match::{ToolMatch, Verdict};
use sailhand_core::sources::spoolman::Spool;

/// What the printer has to compare a file with.
#[derive(Debug, Clone, Copy, Default)]
pub struct FilamentSources {
    pub has_gates: bool,
    /// Gates, lanes or several heads.
    pub has_lanes: bool,
    pub has_spoolman: bool,
}

/// A tool of the file with its grams, which `item` only has as texts.
pub struct PreparedTool<'a> {
    pub found: &'a ToolMatch,
    pub item: &'a ToolMatchItem,
    /// Grams left where the tool prints from.
    pub left: Option<f64>,
}

/// The tools of a prepared file, those that do not fit first. None for a single filament that nothing can be compared
/// with.
pub fn prepared_lanes(tools: &[PreparedTool], sources: FilamentSources) -> Vec<PrintLane> {
    let is_single = tools.len() == 1;
    if is_single && !sources.has_lanes && !sources.has_spoolman {
        return Vec::new();
    }
    let mut tools: Vec<&PreparedTool> = tools.iter().collect();
    tools.sort_by_key(|tool| !tool.found.verdict.differs());
    tools.into_iter().map(|tool| prepared_lane(tool, is_single && !sources.has_lanes, sources)).collect()
}

fn prepared_lane(tool: &PreparedTool, is_only_spool: bool, sources: FilamentSources) -> PrintLane {
    let item = tool.item;
    let is_loaded = !item.gate_empty && (item.loaded_colors.count > 0 || !item.loaded_material.is_empty());
    let compares = sources.has_lanes || sources.has_spoolman;
    let material = if item.wanted_material.is_empty() { &item.loaded_material } else { &item.wanted_material };
    PrintLane {
        tool: if is_only_spool { String::new() } else { format!("T{}", item.tool) }.into(),
        material: material.clone(),
        detail: prepared_detail(tool, is_loaded, is_only_spool, sources).into(),
        detail_warns: tool.found.verdict.differs(),
        compares,
        wanted: item.wanted_colors.clone(),
        loaded: if compares { &item.loaded_colors } else { &item.wanted_colors }.clone(),
        empty: compares && !is_loaded,
        color_elsewhere: item.color_elsewhere,
        verdict: item.verdict.clone(),
        selected: false,
        tools_row: item.tools_row,
        spool_pick: if sources.has_spoolman { item.spool_pick } else { SPOOL_PICK_NONE },
        spool_id: item.spool_id,
        spool_target: item.spool_target.clone(),
    }
}

/// What stands in the way of the tool, else what it needs of what is left.
fn prepared_detail(tool: &PreparedTool, is_loaded: bool, is_only_spool: bool, sources: FilamentSources) -> String {
    match &tool.found.verdict {
        Verdict::NoGate if sources.has_gates => return "→ No gate".to_owned(),
        Verdict::NoGate => return "→ No tool".to_owned(),
        Verdict::GateEmpty => return "→ Empty".to_owned(),
        _ => {}
    }
    if let Some((_, loaded)) = view::material_difference(tool.found) {
        let left =
            tool.left.filter(|_| is_only_spool).map_or_default(|left| format!(" · {}", format::filament_weight(left)));
        return format!("→ {loaded}{left}");
    }
    match (tool.found.needed, tool.left) {
        (Some(needed), Some(left)) => format!("~{}", format::filament_weight_of(needed, left)),
        _ if !is_loaded && sources.has_spoolman => "→ No spool".to_owned(),
        (Some(needed), None) => view::planned_weight(needed),
        (None, Some(left)) => format::filament_weight(left),
        (None, None) => String::new(),
    }
}

/// How the prepared file fits in a line; empty where nothing can be compared.
pub fn prepared_summary(matches: &[ToolMatch], sources: FilamentSources) -> String {
    match matches {
        [only] if !sources.has_lanes => match &only.verdict {
            Verdict::Unknown => String::new(),
            verdict if verdict.differs() => "The spool differs from the file".to_owned(),
            _ => "The spool fits the file".to_owned(),
        },
        _ if matches.iter().all(|found| found.verdict == Verdict::Unknown) => String::new(),
        _ => view::match_summary(matches),
    }
}

/// A lane of the machine during and after a job. `picks_active_spool`: the spool of the lane in use is the active one
/// of Moonraker, which is picked at the extruder.
pub fn job_lane(gate: &MmuGateItem, picks_active_spool: bool) -> PrintLane {
    // A head fed directly knows no availability: its spool's colour says whether there is filament.
    let is_loaded = match gate.availability.as_str() {
        "" => gate.has_color,
        availability => availability == "available" || availability == "buffered",
    };
    PrintLane {
        tool: if gate.tools.is_empty() { &gate.title } else { &gate.tools }.clone(),
        material: if is_loaded { gate.material.clone() } else { "Empty".into() },
        detail: if is_loaded { gate.spool_text.clone() } else { "".into() },
        detail_warns: gate.spool_low,
        loaded: gate.colors.clone(),
        empty: !is_loaded,
        selected: gate.selected,
        spool_pick: if gate.selected && picks_active_spool { SPOOL_PICK_ACTIVE } else { SPOOL_PICK_NONE },
        tools_row: NO_ROW,
        spool_id: gate.spool_id,
        ..PrintLane::default()
    }
}

/// The spool at the extruder of a printer without lanes. `needed`: grams the running print still takes.
pub fn single_spool(spool: Option<&Spool>, needed: Option<f64>) -> PrintLane {
    let Some(spool) = spool else {
        return PrintLane {
            material: "No spool".into(),
            empty: true,
            tools_row: NO_ROW,
            spool_pick: SPOOL_PICK_ACTIVE,
            ..PrintLane::default()
        };
    };
    let left = spool.remaining_weight;
    let runs_out = needed.zip(left).is_some_and(|(needed, left)| needed > left);
    let weight = match (needed, left) {
        (Some(needed), Some(left)) => format::filament_weight_of(needed, left),
        (_, left) => left.map_or_default(format::filament_weight),
    };
    let detail: Vec<String> = [weight, spool.title()].into_iter().filter(|text| !text.is_empty()).collect();
    PrintLane {
        material: spool.material.as_str().into(),
        detail: detail.join(" · ").into(),
        detail_warns: runs_out || (needed.is_none() && spool.is_low()),
        loaded: spool_colors(spool),
        verdict: if runs_out { "differs" } else { "" }.into(),
        tools_row: NO_ROW,
        spool_pick: SPOOL_PICK_ACTIVE,
        spool_id: i32::try_from(spool.id).unwrap_or(-1),
        ..PrintLane::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BarColors;
    use sailhand_core::domain::filament_match::{Difference, ToolRequest};

    const SPOOLMAN: FilamentSources = FilamentSources { has_gates: false, has_lanes: false, has_spoolman: true };
    const GATES: FilamentSources = FilamentSources { has_gates: true, has_lanes: true, has_spoolman: true };

    fn found(tool: usize, verdict: Verdict) -> ToolMatch {
        ToolMatch {
            request: ToolRequest { tool, material: Some("PLA".into()), ..ToolRequest::default() },
            gate: None,
            needed: Some(113.0),
            reserve: None,
            verdict,
            color_elsewhere: false,
        }
    }

    fn other_material() -> Verdict {
        Verdict::Differs(vec![Difference::Material { expected: "PLA".into(), loaded: "PETG".into() }])
    }

    fn lanes(matches: &[ToolMatch], left: Option<f64>, sources: FilamentSources) -> Vec<PrintLane> {
        let items: Vec<ToolMatchItem> = matches
            .iter()
            .map(|found| ToolMatchItem {
                tool: found.request.tool as i32,
                wanted_material: "PLA".into(),
                loaded_material: "PLA".into(),
                loaded_colors: BarColors { count: 1, ..BarColors::default() },
                gate_empty: found.verdict == Verdict::GateEmpty,
                verdict: view::verdict_key(&found.verdict).into(),
                ..ToolMatchItem::default()
            })
            .collect();
        let tools: Vec<PreparedTool> =
            matches.iter().zip(&items).map(|(found, item)| PreparedTool { found, item, left }).collect();
        prepared_lanes(&tools, sources)
    }

    fn details(lanes: &[PrintLane]) -> Vec<(&str, &str)> {
        lanes.iter().map(|lane| (lane.tool.as_str(), lane.detail.as_str())).collect()
    }

    #[test]
    fn tools_that_do_not_fit_come_first_and_say_why() {
        let matches = [
            found(0, Verdict::Fits),
            found(1, other_material()),
            found(2, Verdict::GateEmpty),
            found(3, Verdict::NoGate),
        ];
        let lanes = lanes(&matches, Some(640.0), GATES);
        assert_eq!(details(&lanes), [("T1", "→ PETG"), ("T2", "→ Empty"), ("T3", "→ No gate"), ("T0", "~113 / 640 g")]);
        assert_eq!(lanes.iter().map(|lane| lane.detail_warns).collect::<Vec<_>>(), [true, true, true, false]);
        assert!(lanes[1].empty && !lanes[3].empty);
    }

    #[test]
    fn the_only_spool_needs_no_tool_and_has_room_for_what_is_left() {
        let lanes = lanes(&[found(0, other_material())], Some(38.0), SPOOLMAN);
        assert_eq!(details(&lanes), [("", "→ PETG · 38 g")]);
    }

    #[test]
    fn a_single_filament_without_anything_to_compare_has_no_tile() {
        let sources = FilamentSources::default();
        assert!(lanes(&[found(0, Verdict::Unknown)], None, sources).is_empty());

        let several = lanes(&[found(0, Verdict::Unknown), found(1, Verdict::Unknown)], None, sources);
        assert_eq!(details(&several), [("T0", "~113 g"), ("T1", "~113 g")]);
        assert!(several.iter().all(|lane| !lane.compares && !lane.empty));
    }

    #[test]
    fn the_summary_names_the_spool_or_counts_the_tools() {
        let summary = |verdicts: &[Verdict], sources| {
            let matches: Vec<ToolMatch> = verdicts.iter().map(|verdict| found(0, verdict.clone())).collect();
            prepared_summary(&matches, sources)
        };
        assert_eq!(summary(&[Verdict::Fits], SPOOLMAN), "The spool fits the file");
        assert_eq!(summary(&[other_material()], SPOOLMAN), "The spool differs from the file");
        assert_eq!(summary(&[Verdict::Unknown], SPOOLMAN), "");
        assert_eq!(summary(&[Verdict::Fits, Verdict::GateEmpty], GATES), "1 of 2 tools fit");
        assert_eq!(summary(&[], GATES), "");
    }

    #[test]
    fn a_lane_of_the_machine_is_named_by_its_tools() {
        let gate = MmuGateItem {
            title: "Gate 3".into(),
            tools: "T0 T3".into(),
            availability: "available".into(),
            material: "PETG".into(),
            spool_text: "598 g".into(),
            selected: true,
            ..MmuGateItem::default()
        };
        let lane = job_lane(&gate, false);
        assert_eq!((lane.tool.as_str(), lane.material.as_str(), lane.detail.as_str()), ("T0 T3", "PETG", "598 g"));
        assert!(lane.selected && !lane.empty && lane.spool_pick == SPOOL_PICK_NONE);
        assert_eq!(job_lane(&gate, true).spool_pick, SPOOL_PICK_ACTIVE);

        let empty = job_lane(&MmuGateItem { tools: "".into(), availability: "empty".into(), ..gate }, false);
        assert_eq!((empty.tool.as_str(), empty.material.as_str(), empty.detail.as_str()), ("Gate 3", "Empty", ""));
        assert!(empty.empty);
    }

    #[test]
    fn the_spool_in_use_warns_once_it_does_not_last() {
        let spool = |left| Spool { remaining_weight: Some(left), material: "PLA".into(), ..Spool::default() };
        let lasting = single_spool(Some(&spool(380.0)), Some(33.0));
        assert!(lasting.detail.starts_with("33 / 380 g"), "{}", lasting.detail);
        assert!(!lasting.detail_warns && lasting.verdict.is_empty());

        let short = single_spool(Some(&spool(21.0)), Some(33.0));
        assert!(short.detail_warns && short.verdict == "differs");
        assert!(single_spool(Some(&spool(21.0)), None).detail.starts_with("21 g"));
        assert_eq!(single_spool(None, Some(33.0)).material, "No spool");
    }
}
