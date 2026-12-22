//! The Filament page's view of Happy Hare and AFC: the tiles of the Gates tab (gates or lanes), the load path of the
//! lane last tapped, and for Happy Hare the tools with what the job's file asks of them, the sensors and the state of
//! the MMU.

use crate::items::{
    ActiveSpoolNote, bar_colors, compared_tool_items, fill_loaded, id_or_none, keeping_parts, lane_bar_colors,
    lane_colors, load_path_item, no_path_item, replace_rows, reuse_flags, tool_match_item,
};
use crate::{
    AfcHubReturnItem, AfcToolItem, FilamentPathItem, MmuGateItem, MmuGatePage, MmuPageRange, MmuSensorItem, Printer,
    ToolMatchItem, format, view,
};
use sailhand_core::domain::changer;
use sailhand_core::domain::filament_match::{self, ToolMatch, Verdict};
use sailhand_core::domain::gate_pages::{self, BypassAt, GatePage};
use sailhand_core::domain::heads::{self, HeadRow};
use sailhand_core::domain::lane_filament::{self, SpoolDifference, lane_filament as filament_of};
use sailhand_core::domain::load_path::{self, BufferSide, LoadPath, PathScope};
use sailhand_core::domain::machine_tree::LaneId;
use sailhand_core::domain::machine_tree::SpoolHolder;
use sailhand_core::domain::spools::{self, FilamentColors, Lane};
use sailhand_core::sources::PrinterStatus;
use sailhand_core::sources::compat::afc as afc_compat;
use sailhand_core::sources::happy_hare::{self, LoadedFilament, MmuStatus, PathSensor};
use sailhand_core::sources::klipper::Setup;
use sailhand_core::sources::spoolman::Spool;
use slint::{Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Default)]
pub struct MmuView {
    gates: Rc<VecModel<MmuGateItem>>,
    pages: Rc<VecModel<MmuGatePage>>,
    page_ranges: Rc<VecModel<MmuPageRange>>,
    sensors: Rc<VecModel<MmuSensorItem>>,
    tools: Rc<VecModel<ToolMatchItem>>,
    afc_tools: Rc<VecModel<AfcToolItem>>,
    afc_hub_returns: Rc<VecModel<AfcHubReturnItem>>,
    /// The tools of the file prepared for the print page.
    prepared_tools: Rc<VecModel<ToolMatchItem>>,
    /// The lane of each tile of `gates`, by row; what the dialog's actions address.
    rows: RefCell<Vec<LaneId>>,
    /// The lane whose tile was tapped last (or the bypass); the load path card shows it. `None` until a tap.
    tapped: RefCell<Option<LaneId>>,
}

/// What the Filament page shows besides the MMU itself.
pub struct JobFile<'a> {
    /// The name of the job's file; empty without one.
    pub name: String,
    /// How each tool of the file fits; empty without file or metadata.
    pub matches: &'a [ToolMatch],
    /// Klipper's commands, for what is offered only where its command exists.
    pub klipper: &'a Setup,
}

/// What decides how a lane's spool shows besides the lane itself.
pub struct SpoolContext {
    /// Moonraker is configured for Spoolman.
    pub spoolman_configured: bool,
    /// The spool Moonraker books on, where it is not the one of the lane in use.
    pub active: ActiveSpoolNote,
}

impl MmuView {
    /// Another printer was chosen: its lanes are others, even where the numbers match.
    pub fn forget(&self) {
        *self.tapped.borrow_mut() = None;
    }

    pub fn bind(&self, printer: &Printer) {
        printer.set_mmu_gates(ModelRc::from(self.gates.clone()));
        printer.set_mmu_pages(ModelRc::from(self.pages.clone()));
        printer.set_mmu_page_ranges(ModelRc::from(self.page_ranges.clone()));
        printer.set_mmu_sensors(ModelRc::from(self.sensors.clone()));
        printer.set_mmu_tools(ModelRc::from(self.tools.clone()));
        printer.set_afc_tools(ModelRc::from(self.afc_tools.clone()));
        printer.set_afc_hub_returns(ModelRc::from(self.afc_hub_returns.clone()));
        printer.set_prepared_tools(ModelRc::from(self.prepared_tools.clone()));
    }

    /// The lane of the tile in `row` of the Gates tab, as the commands address it.
    pub fn lane_id(&self, row: usize) -> Option<LaneId> {
        self.rows.borrow().get(row).cloned()
    }

    /// The row of the lane's tile on the Gates tab; -1 without tile.
    pub fn row_of(&self, lane: &LaneId) -> i32 {
        self.rows.borrow().iter().position(|id| id == lane).map_or(-1, |row| row as i32)
    }

    /// Makes the lane the load path card shows (a tap on its tile, or on the bypass).
    pub fn remember_lane(&self, lane: LaneId) {
        *self.tapped.borrow_mut() = Some(lane);
    }

    /// Happy Hare while it has the say, else the lanes of AFC; an enabled Happy Hare that is too old gets a notice
    /// instead.
    pub fn show(
        &self,
        printer: &Printer,
        status: &PrinterStatus,
        lanes: &[Lane],
        heads: &[HeadRow],
        file: &JobFile,
        spool: &SpoolContext,
    ) {
        let in_charge = status.happy_hare();
        printer.set_has_mmu(in_charge.is_some());
        printer.set_spool_at_extruder(spools::spool_at_extruder(status, lanes));
        printer.set_mmu_unsupported(status.mmu.as_ref().is_some_and(MmuStatus::is_too_old));
        let tiles = tile_lanes(status, lanes);
        printer.set_has_lanes(in_charge.is_some() || !tiles.is_empty());
        *self.rows.borrow_mut() = tiles.iter().filter_map(Lane::id).collect();
        replace_rows(&self.gates, tile_items(status, &tiles, heads, file, spool));
        self.show_lane_path(printer, status, lanes);
        self.show_afc(printer, status, lanes, heads, file.klipper);
        let Some(mmu) = in_charge else {
            replace_rows(&self.sensors, Vec::new());
            replace_rows(&self.tools, Vec::new());
            return;
        };

        self.show_tools(printer, mmu, status, lanes, heads, file);
        printer.set_mmu_bypass(mmu.bypass_selected());
        let bypass = bypass_item(mmu);
        printer.set_mmu_has_bypass_filament(bypass.is_some());
        printer.set_mmu_bypass_filament(bypass.unwrap_or_default());
        printer.set_mmu_endless_spool(mmu.endless_spool);
        printer.set_mmu_endless_spool_auto_groups(mmu.endless_spool_auto_groups);
        // The pause shows the selected gate (or the bypass), whatever tile was tapped.
        let colors = match usize::try_from(mmu.gate) {
            Ok(index) => lanes
                .iter()
                .find(|lane| lane.gate == Some(index))
                .map(|lane| lane_colors(status, lane))
                .unwrap_or_default(),
            Err(_) => bypass_colors(mmu),
        };
        let selected_lane = match mmu.gate {
            happy_hare::BYPASS => Some((LaneId::Bypass, BYPASS_LABEL.to_owned())),
            gate => usize::try_from(gate).ok().map(|gate| (LaneId::Gate(gate), format!("Gate {gate}"))),
        };
        let selected_label = selected_lane.as_ref().map(|(_, label)| label.clone());
        let path = match selected_lane {
            Some((lane, _)) => load_path::load_path(status, &lane),
            None => Some(load_path::without_gate_path(mmu)),
        };
        // Loaded to the nozzle the way says nothing new: the print page leaves it out then.
        printer.set_mmu_path_settled(path.as_ref().is_some_and(LoadPath::is_settled));
        let label = selected_label.as_deref().unwrap_or(NO_GATE_LABEL);
        let item = path.map_or_else(no_path_item, |path| load_path_item(&path, PathScope::Whole, label, &colors));
        show_path(printer, Shown::Selected, item);
        let sensors = mmu
            .listed_sensors()
            .into_iter()
            .map(|sensor| MmuSensorItem {
                label: view::mmu_sensor_label(&sensor.name).into(),
                state: view::mmu_sensor_state(sensor.triggered).into(),
            })
            .collect();
        replace_rows(&self.sensors, sensors);
        show_state(printer, mmu);
    }

    /// What the Changer page shows of AFC: its state, the tool map and the lanes that can go back to the hub.
    fn show_afc(&self, printer: &Printer, status: &PrinterStatus, lanes: &[Lane], heads: &[HeadRow], klipper: &Setup) {
        let service = changer::afc_service(status);
        printer.set_has_afc(service.is_some());
        printer.set_afc_can_reset_tool_map(afc_compat::reset_tool_map_command(klipper).is_some());
        printer.set_afc_error(service.as_ref().is_some_and(|service| service.error));
        printer.set_afc_quiet_mode(service.as_ref().is_some_and(|service| service.quiet_mode));
        let virtual_bypass = service.as_ref().and_then(|service| service.virtual_bypass);
        printer.set_afc_has_bypass(virtual_bypass.is_some());
        printer.set_afc_bypass(virtual_bypass.unwrap_or(false));
        printer.set_afc_state(service.as_ref().map_or("", |service| service.state.as_str()).into());
        let returns = service.map_or_else(Vec::new, |service| {
            service
                .hub_returns
                .into_iter()
                .map(|lane| AfcHubReturnItem {
                    enabled: !lane.hub_clear,
                    reason: match &lane.tool_loaded {
                        _ if lane.hub_clear => "Hub is clear".to_owned(),
                        Some(loaded) => format!("Unload {loaded} first"),
                        None => String::new(),
                    }
                    .into(),
                    unit: lane.unit.unwrap_or_default().into(),
                    lane: lane.lane.into(),
                })
                .collect()
        });
        replace_rows(&self.afc_hub_returns, returns);
        let tools = changer::afc_tool_map(status)
            .into_iter()
            .map(|entry| AfcToolItem {
                tool: entry.tool as i32,
                lane_row: self.row_of(&LaneId::Afc(entry.lane.clone())),
                head: head_label(heads, lanes.iter().find(|lane| lane.name.as_deref() == Some(entry.lane.as_str()))),
                lane: entry.lane.into(),
            })
            .collect();
        replace_rows(&self.afc_tools, tools);
    }

    /// The load path card: the lane tapped last while it is still there, else the lane in use.
    fn show_lane_path(&self, printer: &Printer, status: &PrinterStatus, lanes: &[Lane]) {
        let rows = self.rows.borrow();
        let has_bypass = status.happy_hare().is_some();
        let remembered =
            self.tapped.borrow().clone().filter(|lane| rows.contains(lane) || (has_bypass && *lane == LaneId::Bypass));
        let shown = remembered.or_else(|| loaded_lane(status, lanes));
        let Some(lane) = shown else {
            // Happy Hare without a gate still reports the sensors at the head.
            let path = status.happy_hare().map(load_path::without_gate_path);
            show_path(printer, Shown::Lane, path.map_or_else(no_path_item, |path| without_gate_item(&path)));
            printer.set_lane_buffer("".into());
            return;
        };
        let Some(path) = load_path::load_path(status, &lane) else {
            show_path(printer, Shown::Lane, no_path_item());
            printer.set_lane_buffer("".into());
            return;
        };
        let (label, colors) = match &lane {
            LaneId::Gate(gate) => (
                format!("Gate {gate}"),
                lanes
                    .iter()
                    .find(|candidate| candidate.gate == Some(*gate))
                    .map(|candidate| lane_colors(status, candidate))
                    .unwrap_or_default(),
            ),
            LaneId::Bypass => (BYPASS_LABEL.to_owned(), status.happy_hare().map(bypass_colors).unwrap_or_default()),
            LaneId::Afc(name) => (
                name.clone(),
                lanes
                    .iter()
                    .find(|candidate| candidate.name.as_ref() == Some(name))
                    .map(|candidate| lane_colors(status, candidate))
                    .unwrap_or_default(),
            ),
            // The direct feed of a head has no path of its own, so this is not reached.
            LaneId::Head(name) => (name.clone(), FilamentColors::default()),
        };
        show_path(printer, Shown::Lane, load_path_item(&path, PathScope::Whole, &label, &colors));
        printer.set_lane_buffer(path.buffer.map_or("", buffer_word).into());
    }

    /// The pages of the first tab: all tiles of the machine, a page per unit and one for the direct feeds. Call with
    /// the lanes of the tree.
    pub fn show_pages(&self, status: &PrinterStatus, lanes: &[Lane], heads: &[HeadRow]) {
        let tiles = tile_lanes(status, lanes);
        if tiles.is_empty() {
            replace_rows(&self.pages, Vec::new());
            replace_rows(&self.page_ranges, Vec::new());
            return;
        }
        let loaded = tiles.iter().position(|lane| lane.active);
        let bypass = status.happy_hare().map_or(BypassAt::Nowhere, |mmu| bypass_at(mmu, &tiles));
        let view = paged_gates(&tiles, bypass, loaded);
        let range = MmuPageRange { first: 0, count: view.pages.len() as i32, start: view.start as i32 };
        replace_rows(&self.pages, view.pages.iter().map(|page| page_item(page, heads)).collect());
        replace_rows(&self.page_ranges, vec![range]);
    }

    /// The tools of the prepared file with what each prints with; none without a prepared file. Call after `show`, so
    /// that each tool finds its row on the Tools tab.
    pub fn show_prepared_tools(&self, matches: &[ToolMatch], status: &PrinterStatus, lanes: &[Lane]) {
        let mut items = compared_tool_items(matches, status, lanes, |_| true);
        for item in &mut items {
            item.tools_row = self.tools_row(item);
        }
        replace_rows(&self.prepared_tools, items);
    }

    /// The row of the tool on the Tools tab: Happy Hare's tools come first in order, the file's tools without a gate
    /// after them; -1 when it has none.
    fn tools_row(&self, item: &ToolMatchItem) -> i32 {
        let has_gate = item.gate >= 0;
        self.tools
            .iter()
            .position(|row| row.tool == item.tool && (row.gate >= 0) == has_gate)
            .and_then(|row| i32::try_from(row).ok())
            .unwrap_or(-1)
    }

    /// The tools of Happy Hare with what the job's file asks of them, then the file's tools that have no gate; and the
    /// line about the file above them.
    fn show_tools(
        &self,
        printer: &Printer,
        mmu: &MmuStatus,
        status: &PrinterStatus,
        lanes: &[Lane],
        heads: &[HeadRow],
        file: &JobFile,
    ) {
        let matches = file.matches;
        let busy = filament_match::busy_gates(matches);
        let mapped = mmu
            .tool_to_gate
            .iter()
            .enumerate()
            .map(|(tool, gate)| (tool, Some(*gate), matches.iter().find(|found| found.request.tool == tool)));
        let without_gate = matches
            .iter()
            .filter(|found| found.verdict == Verdict::NoGate)
            .map(|found| (found.request.tool, None, Some(found)));
        let tools = mapped
            .chain(without_gate)
            .enumerate()
            .map(|(row, (tool, gate, found))| {
                let mut item = tool_match_item(tool, gate, matches);
                item.lacks_tool_command = file.klipper.has_tool_command(tool) == Some(false);
                item.gate_row = gate.map_or(-1, |gate| self.row_of(&LaneId::Gate(gate)));
                item.head = head_label(heads, gate.and_then(|gate| lanes.iter().find(|lane| lane.gate == Some(gate))));
                if let Some(state) = gate.and_then(|gate| mmu.gates.iter().find(|state| state.index == gate)) {
                    // A tool of the file shares the reserve with the other tools of its group.
                    let reserve = found.map_or_else(
                        || filament_match::endless_spool_reserve(state.index, &busy, status, lanes),
                        |found| found.reserve,
                    );
                    fill_loaded(&mut item, &filament_match::gate_supply(state.index, status, lanes), reserve);
                }
                let fitting = found.is_some().then(|| filament_match::fitting_gates(matches, tool, status, lanes));
                item.fitting_gates = reuse_flags(self.tools.row_data(row).map(|old| old.fitting_gates), fitting);
                item
            })
            .collect();
        replace_rows(&self.tools, tools);
        printer.set_mmu_match_file(if matches.is_empty() { String::new() } else { file.name.clone() }.into());
        printer.set_mmu_match_summary(view::match_summary(matches).into());
        printer.set_mmu_match_verdict(view::combined_verdict(matches.iter().map(|found| &found.verdict)).into());
    }
}

/// The lanes that are tiles of the first tab, in the order of the tree (head by head): the gates of Happy Hare while
/// it has the say, else the lanes of AFC, and the direct feeds of swappable heads. Direct feeds alone are tiles only
/// with more than one of them: one lane needs no tab.
fn tile_lanes(status: &PrinterStatus, lanes: &[Lane]) -> Vec<Lane> {
    let happy_hare = status.happy_hare().is_some();
    let in_charge = |lane: &Lane| match (lane.gate, &lane.name) {
        (Some(_), _) => happy_hare,
        (None, Some(_)) => !happy_hare && status.afc.is_some(),
        (None, None) => lane.head.is_some(),
    };
    let tiles: Vec<Lane> = lanes.iter().filter(|lane| in_charge(lane)).cloned().collect();
    let has_changer = happy_hare || status.afc.is_some();
    if has_changer || tiles.len() > 1 { tiles } else { Vec::new() }
}

/// The bypass is the machine's, not a head's: it sits on the unit that has it. Where the units do not say, it goes to
/// the last unit of gates.
fn bypass_at(mmu: &MmuStatus, tiles: &[Lane]) -> BypassAt {
    match mmu.bypass_unit() {
        Some(unit) => BypassAt::Unit(unit),
        None => tiles
            .iter()
            .rev()
            .find(|lane| lane.gate.is_some())
            .and_then(|lane| lane.unit)
            .map_or(BypassAt::Nowhere, BypassAt::Unit),
    }
}

/// The lane in use: the selected gate or bypass of Happy Hare, the lane loaded in AFC.
fn loaded_lane(status: &PrinterStatus, lanes: &[Lane]) -> Option<LaneId> {
    if let Some(mmu) = status.happy_hare() {
        return match mmu.gate {
            _ if mmu.bypass_selected() => Some(LaneId::Bypass),
            gate => usize::try_from(gate).ok().map(LaneId::Gate),
        };
    }
    tile_lanes(status, lanes).iter().find(|lane| lane.active).and_then(Lane::id)
}

/// Which of the two paths of the UI: the one of the tapped lane (Gates tab) or of the selected gate (print page).
#[derive(Clone, Copy)]
enum Shown {
    Lane,
    Selected,
}

/// Sets a path, keeping the parts model that is shown while the parts are the same.
fn show_path(printer: &Printer, shown: Shown, path: FilamentPathItem) {
    match shown {
        Shown::Lane => printer.set_lane_path(keeping_parts(path, &printer.get_lane_path())),
        Shown::Selected => printer.set_mmu_path(keeping_parts(path, &printer.get_mmu_path())),
    }
}

/// The card of Happy Hare with no gate selected; the filament's colour is not known.
fn without_gate_item(path: &LoadPath) -> FilamentPathItem {
    load_path_item(path, PathScope::Whole, NO_GATE_LABEL, &FilamentColors::default())
}

/// The side the buffer leans to as the word the UI maps (`MmuTexts.buffer`).
fn buffer_word(side: BufferSide) -> &'static str {
    match side {
        BufferSide::Tension => "tension",
        BufferSide::Neutral => "neutral",
        BufferSide::Compression => "compressed",
        BufferSide::Unknown => "unknown",
    }
}

/// Names the piece of the load path while no gate is selected.
const NO_GATE_LABEL: &str = "No gate";
/// Names the bypass on its tile and its piece of the load path.
const BYPASS_LABEL: &str = "Bypass";

/// The colour of the filament Happy Hare keeps for the bypass; none while it keeps none.
fn bypass_colors(mmu: &MmuStatus) -> FilamentColors {
    let color = mmu.bypass_filament.as_ref().and_then(|filament| filament.color);
    FilamentColors { colors: color.into_iter().collect(), longitudinal: false }
}

/// The filament Happy Hare keeps for the selected bypass, as the tile of a gate shows it; `None` while it keeps none.
fn bypass_item(mmu: &MmuStatus) -> Option<MmuGateItem> {
    let filament = mmu.bypass_filament.as_ref()?;
    Some(MmuGateItem {
        title: BYPASS_LABEL.into(),
        index: -1,
        name: filament.name.as_str().into(),
        material: filament.material.as_str().into(),
        colors: bar_colors(&bypass_colors(mmu)),
        has_color: filament.color.is_some(),
        group: -1,
        selected: mmu.bypass_selected(),
        loaded: mmu.bypass_selected() && mmu.filament != LoadedFilament::Unloaded,
        spool_id: id_or_none(filament.spool_id),
        temperature: whole_degrees(filament.temperature),
        docked_head_row: -1,
        ..MmuGateItem::default()
    })
}

/// Tiles on a page of the Gates tab, the bypass included: all on one page up to this many.
const SLOTS_ON_ONE_PAGE: usize = 5;
/// Tiles per page once there are several pages: the arrows take room, and a narrower tile would cut its state word.
const SLOTS_PER_PAGE_WITH_ARROWS: usize = 4;

/// The tiles on pages: one page while they fit, otherwise fewer per page beside the arrows.
fn paged_gates(tiles: &[Lane], bypass: BypassAt, loaded: Option<usize>) -> gate_pages::GatePages {
    let single = gate_pages::gate_pages(tiles, bypass, loaded, SLOTS_ON_ONE_PAGE);
    if single.pages.len() <= 1 {
        return single;
    }
    gate_pages::gate_pages(tiles, bypass, loaded, SLOTS_PER_PAGE_WITH_ARROWS)
}

/// The caption names the head by its label (`T1`), not by its section.
fn page_item(page: &GatePage, heads: &[HeadRow]) -> MmuGatePage {
    let head = page.head.as_ref().map(|name| heads.iter().find(|row| &row.name == name).map_or(name, |row| &row.label));
    let (first, last) = page.gates.map_or((-1, -1), |(first, last)| (first as i32, last as i32));
    MmuGatePage {
        first_row: page.first_row as i32,
        count: page.count as i32,
        bypass: page.bypass,
        unit: page.unit.clone().unwrap_or_default().into(),
        head: head.cloned().unwrap_or_default().into(),
        first_gate: first,
        last_gate: last,
    }
}

/// What the sensors of a lane say, for its dialog: `""` for a sensor that is not fitted, else `"off"`, `"detected"`
/// or `"empty"`.
fn sensor_key(sensor: PathSensor) -> &'static str {
    match sensor {
        PathSensor::Absent => "",
        PathSensor::Off => "off",
        PathSensor::Free => "empty",
        PathSensor::Triggered => "detected",
    }
}

/// What the tiles show: the gates of Happy Hare, the lanes of AFC and the direct feeds of heads, one item per tile.
fn tile_items(
    status: &PrinterStatus,
    tiles: &[Lane],
    heads: &[HeadRow],
    file: &JobFile,
    spool: &SpoolContext,
) -> Vec<MmuGateItem> {
    tiles
        .iter()
        .map(|lane| {
            let mut item = match (lane.gate, lane.name.as_deref()) {
                (Some(gate), _) => status
                    .happy_hare()
                    .and_then(|mmu| mmu.gates.iter().find(|state| state.index == gate).map(|state| (mmu, state)))
                    .map(|(mmu, state)| gate_item(status, mmu, state, file.matches))
                    .unwrap_or_default(),
                (None, Some(name)) => lane_item(status, lane, name),
                (None, None) => direct_item(lane, heads),
            };
            fill_lane_filament(&mut item, lane, status, spool);
            fill_docked_head(&mut item, lane, heads, status, file.klipper);
            item
        })
        .collect()
}

/// The lane feeds a head that waits in its dock: the tile says which, and where the head is picked up.
/// The label of the head `lane` feeds where there are several heads, else "".
fn head_label(heads: &[HeadRow], lane: Option<&Lane>) -> SharedString {
    lane.and_then(|lane| heads::lane_head(heads, lane)).map(|row| row.label.as_str().into()).unwrap_or_default()
}

fn fill_docked_head(item: &mut MmuGateItem, lane: &Lane, heads: &[HeadRow], status: &PrinterStatus, klipper: &Setup) {
    if let Some(row) = heads::docked_head(heads, lane) {
        item.docked_head = row.label.as_str().into();
        item.docked_head_row = heads.iter().position(|candidate| candidate.name == row.name).map_or(-1, |at| at as i32);
    }
    item.load_waits_for_head = heads::load_waits_for_head(heads, lane);
    if let Some(extrude) = heads::docked_extrude(klipper, status, heads, lane) {
        item.docked_extrude = true;
        item.docked_extruder = extrude.extruder.into();
        item.docked_hot = extrude.hot;
        item.docked_changer_ready = extrude.changer_ready;
        item.docked_limit = extrude.limit_mm as f32;
        // The spool's temperature as the lane takes it; the lane is not in use, so `recommended_temperature` skips it.
        let target = lane.spool.as_ref().and_then(|spool| lane_filament::spool_temperature(lane, spool, status));
        item.docked_heat_target = target.map_or(0.0, |target| target.round() as f32);
    }
}

/// A gate of Happy Hare.
fn gate_item(
    status: &PrinterStatus,
    mmu: &MmuStatus,
    gate: &happy_hare::MmuGate,
    matches: &[ToolMatch],
) -> MmuGateItem {
    let selected = usize::try_from(mmu.gate) == Ok(gate.index);
    let path = load_path::load_path(status, &LaneId::Gate(gate.index)).unwrap_or_else(LoadPath::empty);
    MmuGateItem {
        entry_sensor: sensor_key(path.entry).into(),
        exit_sensor: sensor_key(path.exit).into(),
        sensor_conflict: load_path::sensor_contradicts_gate(&path, gate.availability),
        title: format!("Gate {}", gate.index).into(),
        loaded: selected && mmu.filament != LoadedFilament::Unloaded,
        index: gate.index as i32,
        availability: view::mmu_availability(gate.availability).into(),
        tools: view::gate_tools_text(&gate.tools).into(),
        file_verdict: view::combined_verdict(
            matches.iter().filter(|found| found.gate == Some(gate.index)).map(|found| &found.verdict),
        )
        .into(),
        group: id_or_none(gate.endless_spool_group),
        selected,
        check_unloads_first: mmu.unloads_before_checking(gate.index),
        temperature: whole_degrees(gate.temperature),
        docked_head_row: -1,
        ..MmuGateItem::default()
    }
}

/// A lane of AFC: what AFC reports of it.
fn lane_item(status: &PrinterStatus, lane: &Lane, name: &str) -> MmuGateItem {
    let reported = status.afc.as_ref().and_then(|afc| afc.lane(name));
    let path = load_path::load_path(status, &LaneId::Afc(name.to_owned())).unwrap_or_else(LoadPath::empty);
    MmuGateItem {
        entry_sensor: sensor_key(path.entry).into(),
        exit_sensor: sensor_key(path.exit).into(),
        sensor_conflict: false,
        title: name.into(),
        index: -1,
        availability: if lane.empty { "empty" } else { "available" }.into(),
        tools: view::gate_tools_text(&lane.tools).into(),
        file_verdict: "".into(),
        group: -1,
        selected: lane.active,
        loaded: lane.active,
        check_unloads_first: false,
        temperature: whole_degrees(reported.map(|lane| lane.load_temperature)),
        docked_head_row: -1,
        ..MmuGateItem::default()
    }
}

/// The direct feed of a head, named like the head; it knows no availability of its own.
fn direct_item(lane: &Lane, heads: &[HeadRow]) -> MmuGateItem {
    let head = lane.head.as_deref().and_then(|name| heads.iter().find(|row| row.name == name));
    MmuGateItem {
        title: head.map_or_else(String::new, |row| row.label.clone()).into(),
        index: -1,
        group: -1,
        selected: lane.active,
        loaded: lane.active,
        docked_head_row: -1,
        ..MmuGateItem::default()
    }
}

/// What the core says of the filament in a lane: the copy of its source with the spool's grams, the rules for the
/// dialog, where the spool differs from the copy, and the notice for the lane in use.
fn fill_lane_filament(item: &mut MmuGateItem, lane: &Lane, status: &PrinterStatus, context: &SpoolContext) {
    let filament = filament_of(lane, status);
    let rules = lane_filament::lane_spool_rules(lane, status, context.spoolman_configured);
    // A gate in Happy Hare's `off` holds the active spool, not a spool of its own.
    let own_spool = lane.spool.as_ref().filter(|_| lane.spool_holder() != Some(SpoolHolder::ActiveSpool));
    item.name = filament.name.clone().unwrap_or_default().into();
    item.material = filament.material.clone().unwrap_or_default().into();
    item.colors = lane_bar_colors(&filament);
    item.has_color = !filament.colors.is_empty();
    item.spool_text = view::lane_remaining(filament.left).into();
    item.spool_low = own_spool.is_some_and(Spool::is_low);
    item.spool_id = id_or_none(lane.spool_id);
    item.sets_filament = rules.values_editable;
    item.can_pick_spool = rules.picks_spool;
    item.can_refresh_spool = rules.refreshes;
    item.spool_differs = !filament.spool_differences.is_empty();
    if item.spool_differs {
        item.spool_colors = own_spool.map(crate::items::spool_colors).unwrap_or_default();
    }
    for difference in &filament.spool_differences {
        match difference {
            SpoolDifference::Material { spool, .. } => {
                item.material_differs = true;
                item.spool_material = spool.as_str().into();
            }
            SpoolDifference::Color { .. } => item.color_differs = true,
            SpoolDifference::Temperature { spool, .. } => {
                item.temperature_differs = true;
                item.spool_temperature = format::temperature(*spool, 0).into();
            }
        }
    }
    if lane.active && context.active.differs {
        item.active_spool_differs = true;
        item.active_spool_title = context.active.title.clone();
        item.active_spool_colors = context.active.colors.clone();
    }
}

/// A nozzle temperature for a tile in whole °C; 0 for none.
fn whole_degrees(celsius: Option<f64>) -> i32 {
    celsius.filter(|celsius| *celsius > 0.0).map_or(0, |celsius| celsius.round() as i32)
}

/// The state of the MMU: what it holds, does and reports.
fn show_state(printer: &Printer, mmu: &MmuStatus) {
    printer.set_mmu_filament(view::mmu_filament(mmu.filament).into());
    printer.set_mmu_action(mmu.action.as_str().into());
    printer.set_mmu_gate(mmu.gate.max(-1));
    printer.set_mmu_tool(mmu.tool.max(-1));
    printer.set_mmu_paused(mmu.paused);
    printer.set_mmu_locked(mmu.locked);
    printer.set_mmu_homed(mmu.homed);
    printer.set_mmu_servo(view::mmu_servo(mmu.servo).into());
    printer.set_mmu_has_buffer(mmu.sync_feedback.is_some());
    let feedback = mmu.sync_feedback.unwrap_or_default();
    printer.set_mmu_sync_feedback(feedback.enabled);
    printer.set_mmu_buffer_state(view::mmu_buffer_state(feedback.state).into());
    printer.set_mmu_buffer_bias(feedback.bias as f32);
    printer.set_mmu_buffer_sides(view::mmu_buffer_sides(feedback.sides).into());
    let flowguard = mmu.flowguard.clone().unwrap_or_default();
    printer.set_mmu_flowguard_state(view::mmu_flowguard_state(flowguard.state()).into());
    let detail: Vec<&str> =
        [flowguard.trigger.as_str(), flowguard.reason.as_str()].into_iter().filter(|part| !part.is_empty()).collect();
    printer.set_mmu_flowguard_detail(detail.join(": ").into());
    let reading = flowguard.reading();
    printer.set_mmu_flowguard_level(flowguard.active_level() as f32);
    printer.set_mmu_flowguard_statement(view::flowguard_statement(reading.statement).into());
    printer.set_mmu_flowguard_percent(reading.percent as i32);
    printer.set_mmu_flowguard_line(view::emphasis_severity(reading.line));
    printer.set_mmu_flowguard_tangle_end(view::emphasis_severity(reading.tangle_end));
    printer.set_mmu_flowguard_clog_end(view::emphasis_severity(reading.clog_end));
    printer.set_mmu_flowguard_strip(view::emphasis_severity(reading.strip));
    printer.set_mmu_buffer_marker(view::buffer_marker_severity(reading.line, feedback.state));
    printer.set_mmu_has_tangle_threshold(flowguard.tangle_threshold.is_some());
    printer.set_mmu_tangle_threshold(flowguard.tangle_threshold.unwrap_or_default() as f32);
    printer.set_mmu_has_extreme_threshold(flowguard.extreme_threshold.is_some());
    printer.set_mmu_extreme_threshold(flowguard.extreme_threshold.unwrap_or_default() as f32);
    printer.set_mmu_has_flow_rate(mmu.flow_rate.is_some());
    printer.set_mmu_flow_rate(mmu.flow_rate.map_or(0.0, |rate| rate.value as f32));
    printer.set_mmu_flow_measured(mmu.flow_rate.is_some_and(|rate| rate.is_measured()));
    printer.set_mmu_encoder_headroom(mmu.encoder_headroom.map(view::encoder_headroom).unwrap_or_default().into());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(tool: i32, gate: i32) -> ToolMatchItem {
        ToolMatchItem { tool, gate, ..ToolMatchItem::default() }
    }

    fn tile(name: &str, active: bool) -> Lane {
        Lane {
            gate: None,
            name: Some(name.into()),
            unit: Some(0),
            unit_name: None,
            head: None,
            extruder: "extruder".into(),
            tools: vec![1],
            spool_id: None,
            gate_holds_spool: false,
            spool_by_tool: false,
            spool: None,
            empty: false,
            active,
        }
    }

    fn afc_status() -> PrinterStatus {
        let lane = |name: &str, in_tool| sailhand_core::sources::afc::AfcLane {
            name: name.into(),
            in_tool,
            filled: true,
            material: "PLA".into(),
            color: Some([255, 0, 0, 255]),
            ..Default::default()
        };
        PrinterStatus {
            afc: Some(sailhand_core::sources::afc::AfcStatus {
                lanes: vec![lane("lane1", false), lane("lane2", true)],
                ..Default::default()
            }),
            ..PrinterStatus::default()
        }
    }

    fn tiles_per_page(gates: usize) -> Vec<usize> {
        let tiles: Vec<Lane> = (0..gates).map(|gate| tile(&format!("lane{gate}"), false)).collect();
        let view = paged_gates(&tiles, BypassAt::LastUnit, None);
        view.pages.iter().map(|page| page.count + usize::from(page.bypass)).collect()
    }

    #[test]
    fn gates_stay_on_one_page_while_five_tiles_fit_and_go_four_per_page_beside_the_arrows() {
        assert_eq!(tiles_per_page(4), [5]);
        assert!(tiles_per_page(8).iter().all(|&tiles| tiles <= SLOTS_PER_PAGE_WITH_ARROWS));
        assert_eq!(tiles_per_page(8).iter().sum::<usize>(), 9);
    }

    #[test]
    fn lanes_of_afc_are_tiles_named_by_their_lane() {
        let status = afc_status();
        let lanes = [tile("lane1", false), tile("lane2", true)];
        let tiles = tile_lanes(&status, &lanes);
        let items = items_of(&status, &tiles, &[]);
        assert_eq!(items.iter().map(|item| item.title.to_string()).collect::<Vec<_>>(), ["lane1", "lane2"]);
        assert_eq!((items[0].loaded, items[1].loaded), (false, true));
        assert_eq!(
            (items[0].index, items[0].tools.to_string(), items[0].material.to_string()),
            (-1, "T1".into(), "PLA".into())
        );
        assert_eq!(loaded_lane(&status, &lanes), Some(LaneId::Afc("lane2".into())));
    }

    /// AFC's multiple mapping: a lane shows all its tools, like a gate of Happy Hare.
    #[test]
    fn an_afc_lane_with_several_tools_shows_them_all() {
        let status = afc_status();
        let lanes = [Lane { tools: vec![0, 3], ..tile("lane1", false) }, tile("lane2", true)];
        let tiles = tile_lanes(&status, &lanes);
        let items = items_of(&status, &tiles, &[]);
        assert_eq!(items[0].tools.to_string(), "T0 T3");
    }

    #[test]
    fn the_card_shows_the_lane_tapped_last_while_it_exists() {
        let view = MmuView::default();
        *view.rows.borrow_mut() = vec![LaneId::Afc("lane1".into()), LaneId::Afc("lane2".into())];
        view.remember_lane(LaneId::Afc("lane1".into()));
        assert_eq!(view.lane_id(1), Some(LaneId::Afc("lane2".into())));
        assert_eq!(view.lane_id(2), None);
        assert!(view.rows.borrow().contains(view.tapped.borrow().as_ref().unwrap()));
    }

    #[test]
    fn a_buffer_side_maps_to_the_words_of_the_ui() {
        assert_eq!(buffer_word(BufferSide::Compression), "compressed");
        assert_eq!(buffer_word(BufferSide::Unknown), "unknown");
    }

    #[test]
    fn a_tool_finds_its_row_on_the_tools_tab() {
        let view = MmuView::default();
        // Happy Hare's tools in order, then a tool of the file without a gate.
        replace_rows(&view.tools, vec![item(0, 2), item(1, 0), item(5, -1)]);
        assert_eq!(view.tools_row(&item(1, 0)), 1);
        assert_eq!(view.tools_row(&item(5, -1)), 2);
        assert_eq!(view.tools_row(&item(7, -1)), -1);
    }

    fn happy_hare(mode: happy_hare::SpoolmanMode) -> PrinterStatus {
        let gate = |index, spool_id| happy_hare::MmuGate {
            index,
            material: "PLA".into(),
            color: Some([255, 0, 0, 255]),
            spool_id: Some(spool_id),
            ..happy_hare::MmuGate::default()
        };
        PrinterStatus {
            mmu: Some(MmuStatus {
                version: "4.2.0".into(),
                enabled: true,
                num_gates: 2,
                gate: 1,
                filament: LoadedFilament::Loaded,
                spoolman: mode,
                gates: vec![gate(0, 3), gate(1, 4)],
                ..MmuStatus::default()
            }),
            ..PrinterStatus::default()
        }
    }

    fn spoolman_with(spools: Vec<Spool>) -> sailhand_core::sources::spoolman::SpoolmanState {
        sailhand_core::sources::spoolman::SpoolmanState {
            connected: true,
            spools: spools.into_iter().map(|spool| (spool.id, spool)).collect(),
            ..Default::default()
        }
    }

    fn items_of(status: &PrinterStatus, tiles: &[Lane], heads: &[HeadRow]) -> Vec<MmuGateItem> {
        items_in(status, tiles, heads, &no_notice())
    }

    fn items_with(status: &PrinterStatus, tiles: &[Lane], context: &SpoolContext) -> Vec<MmuGateItem> {
        items_in(status, tiles, &[], context)
    }

    fn items_in(status: &PrinterStatus, tiles: &[Lane], heads: &[HeadRow], context: &SpoolContext) -> Vec<MmuGateItem> {
        let setup = Setup::default();
        let file = JobFile { name: String::new(), matches: &[], klipper: &setup };
        tile_items(status, tiles, heads, &file, context)
    }

    fn no_notice() -> SpoolContext {
        SpoolContext { spoolman_configured: true, active: ActiveSpoolNote::default() }
    }

    #[test]
    fn a_lane_of_afc_shows_the_weight_it_counts_down_itself_with_a_tilde() {
        let mut status = afc_status();
        status.afc.as_mut().unwrap().lanes[0].weight = Some(812.0);
        let lanes = [tile("lane1", false), tile("lane2", true)];
        let items = items_of(&status, &tile_lanes(&status, &lanes), &[]);
        assert_eq!(items[0].spool_text.as_str(), "~812 g");
        assert_eq!(items[0].material.as_str(), "PLA");
        // Without a spool the values are set by hand, and there is nothing to refresh.
        assert_eq!((items[0].sets_filament, items[0].can_refresh_spool, items[0].spool_differs), (true, false, false));
    }

    #[test]
    fn a_gate_tile_keeps_the_copy_and_tells_where_its_spool_differs() {
        let status = happy_hare(happy_hare::SpoolmanMode::Push);
        let spool = |id, material: &str| Spool {
            id,
            material: material.into(),
            colors: vec![[255, 0, 0, 255]],
            remaining_weight: Some(640.0),
            ..Spool::default()
        };
        let lanes =
            sailhand_core::domain::spools::lanes(&status, &spoolman_with(vec![spool(3, "PETG"), spool(4, "PLA")]));
        let items = items_of(&status, &tile_lanes(&status, &lanes), &[]);
        // The copy still says PLA; Spoolman's PETG is kept beside it.
        assert_eq!(items[0].material.as_str(), "PLA");
        assert_eq!(items[0].spool_text.as_str(), "640 g");
        assert_eq!(
            (items[0].spool_differs, items[0].material_differs, items[0].color_differs, items[0].temperature_differs),
            (true, true, false, false)
        );
        assert_eq!(items[0].spool_material.as_str(), "PETG");
        assert_eq!(items[0].spool_colors.count, 1);
        assert!(items[0].can_pick_spool && items[0].can_refresh_spool && !items[0].sets_filament);
        assert!(!items[1].spool_differs);
        assert_eq!(items[1].spool_material.as_str(), "");
    }

    #[test]
    fn the_notice_of_the_active_spool_lands_on_the_gate_in_use_only() {
        let status = happy_hare(happy_hare::SpoolmanMode::Push);
        let lanes = sailhand_core::domain::spools::lanes(&status, &spoolman_with(Vec::new()));
        let context = SpoolContext {
            spoolman_configured: true,
            active: ActiveSpoolNote { differs: true, title: "Teal PETG".into(), ..ActiveSpoolNote::default() },
        };
        let items = items_with(&status, &tile_lanes(&status, &lanes), &context);
        assert_eq!((items[0].active_spool_differs, items[1].active_spool_differs), (false, true));
        assert_eq!(items[1].active_spool_title.as_str(), "Teal PETG");
        assert_eq!(items[0].active_spool_title.as_str(), "");
    }

    /// Three heads: `T0` with Happy Hare's unit, `T1` and `T2` fed directly; `mounted` is the one on the carriage.
    fn mixed(mounted: usize) -> (PrinterStatus, Vec<Lane>, Vec<HeadRow>) {
        use sailhand_core::sources::toolchanger::{ToolHead, ToolchangerStatus};
        let head = |number: usize, extruder: &str| ToolHead {
            name: format!("T{number}"),
            number: Some(number),
            extruder: Some(extruder.into()),
            fan: None,
            active: number == mounted,
        };
        let mut status = happy_hare(happy_hare::SpoolmanMode::Push);
        status.toolchanger = Some(ToolchangerStatus {
            status: "ready".into(),
            heads: vec![head(0, "extruder"), head(1, "extruder1"), head(2, "extruder2")],
            selected: Some(mounted),
            ..ToolchangerStatus::default()
        });
        let tree = sailhand_core::domain::machine_tree::MachineTree::build(&status);
        let lanes = tree.lanes(&Default::default());
        let rows = heads::head_rows(&Default::default(), &tree, &status, &lanes);
        (status, lanes, rows)
    }

    #[test]
    fn the_tiles_of_a_tool_changer_with_one_unit_are_the_gates_and_then_the_direct_feeds() {
        let (status, lanes, rows) = mixed(0);
        let gates = status.mmu.as_ref().unwrap().gates.len();

        let tiles = tile_lanes(&status, &lanes);
        let items = items_of(&status, &tiles, &rows);

        assert_eq!(tiles.len(), gates + 2);
        let titles: Vec<String> = items.iter().skip(gates).map(|item| item.title.to_string()).collect();
        assert_eq!(titles, ["T1", "T2"]);
        assert_eq!(items[gates].index, -1);
        let ids: Vec<LaneId> = tiles.iter().filter_map(Lane::id).collect();
        assert_eq!(&ids[gates..], [LaneId::Head("T1".into()), LaneId::Head("T2".into())]);
    }

    #[test]
    fn a_tool_row_names_the_head_its_gate_or_lane_feeds() {
        let (_, lanes, rows) = mixed(1);
        let gate = lanes.iter().find(|lane| lane.gate == Some(0));
        let direct = lanes.iter().find(|lane| lane.head.as_deref() == Some("T2") && lane.gate.is_none());

        assert_eq!(head_label(&rows, gate).as_str(), "T0", "the unit sits on T0, mounted or not");
        assert_eq!(head_label(&rows, direct).as_str(), "T2");
        assert_eq!(head_label(&rows, None).as_str(), "", "a tool without gate");
        assert_eq!(head_label(&rows[..1], gate).as_str(), "", "one head needs no name");
    }

    #[test]
    fn a_lane_waits_for_its_head_while_that_head_is_docked() {
        let (status, lanes, rows) = mixed(0);
        let items = items_of(&status, &tile_lanes(&status, &lanes), &rows);
        let gates = status.mmu.as_ref().unwrap().gates.len();

        assert!(items[..gates].iter().all(|item| item.docked_head.is_empty()), "T0 carries the unit and is mounted");
        assert_eq!(items[gates].docked_head.as_str(), "T1");
        assert_eq!(items[gates].docked_head_row, 1);
        assert!(items[gates].load_waits_for_head);

        let (status, lanes, rows) = mixed(1);
        let items = items_of(&status, &tile_lanes(&status, &lanes), &rows);
        assert!(items[..gates].iter().all(|item| item.docked_head.as_str() == "T0"));
        assert_eq!(items[gates].docked_head.as_str(), "");
    }

    #[test]
    fn direct_feeds_of_a_tool_changer_alone_are_tiles_but_one_lane_is_none() {
        let (mut status, ..) = mixed(0);
        status.mmu = None;
        let tree = sailhand_core::domain::machine_tree::MachineTree::build(&status);
        let lanes = tree.lanes(&Default::default());
        assert_eq!(tile_lanes(&status, &lanes).len(), 3);
        assert!(
            tile_lanes(
                &PrinterStatus::default(),
                &sailhand_core::domain::machine_tree::MachineTree::default().lanes(&Default::default())
            )
            .is_empty()
        );
    }

    #[test]
    fn the_spool_is_picked_at_the_extruder_without_a_changer_or_with_happy_hare_off() {
        use happy_hare::SpoolmanMode::{Off, Pull, Push, Readonly};
        let at_extruder = |status: &PrinterStatus| spools::spool_at_extruder(status, &[]);
        assert!(at_extruder(&PrinterStatus::default()));
        assert!(at_extruder(&happy_hare(Off)));
        assert!(!at_extruder(&happy_hare(Push)));
        assert!(!at_extruder(&happy_hare(Pull)));
        assert!(!at_extruder(&happy_hare(Readonly)));
        assert!(!at_extruder(&afc_status()));
    }

    #[test]
    fn the_bypass_filament_shows_like_a_gate_and_nothing_without_one() {
        use sailhand_core::sources::happy_hare::BypassFilament;
        let mut mmu = MmuStatus { gate: happy_hare::BYPASS, filament: LoadedFilament::Loaded, ..MmuStatus::default() };
        assert_eq!(bypass_item(&mmu), None);
        mmu.bypass_filament = Some(BypassFilament {
            name: "Orange".into(),
            material: "PETG".into(),
            color: Some([0xff, 0x80, 0x00, 0xff]),
            spool_id: None,
            temperature: Some(239.6),
        });

        let item = bypass_item(&mmu).expect("the bypass carries a filament");

        assert_eq!((item.title.as_str(), item.material.as_str(), item.name.as_str()), ("Bypass", "PETG", "Orange"));
        assert_eq!((item.has_color, item.colors.count, item.temperature, item.spool_id), (true, 1, 240, -1));
        assert!(item.selected && item.loaded);
        assert_eq!(item.availability.as_str(), "");
    }
}
