//! AFC ("Automated Filament Control" of Armored Turtle, the software of the Box Turtle and others): its lanes, the
//! lane in use and, on a tool changer of AFC (`[AFC_Toolchanger]`), its heads.
//!
//! Objects and fields follow AFC-Klipper-Add-On at commit 5ea84ea: `AFC.get_status` (`AFC.py` L2537), a lane's
//! (`AFC_lane.py` L2183; Box Turtle lanes are `AFC_stepper <name>`, other units and the heads of a tool changer
//! `AFC_lane <name>`), `AFC_extruder.get_status` (`AFC_extruder.py` L1065). The Klipper extruder of an
//! `[AFC_extruder <name>]` is only in its configuration (`extruder_name`, the section's own name by default,
//! `AFC_extruder.py` L222); a lane names its `AFC_extruder`, not the Klipper extruder.

use super::ObjectStore;
use super::compat::afc as compat;
use super::fields::{count, flag, section, text};
use super::klipper::{DEFAULT_MIN_EXTRUDE_TEMP, LaneDrive};
use super::subscription::Subscription;
use crate::color::{self, Rgba};
use serde_json::Value;

const AFC_OBJECT: &str = "AFC";
/// A lane with a motor of its own, as its object and as its section in `configfile.settings`.
const STEPPER_LANE_PREFIX: &str = "AFC_stepper ";
const STEPPER_LANE_SECTION: &str = "afc_stepper ";
const LANE_PREFIXES: [&str; 2] = [STEPPER_LANE_PREFIX, "AFC_lane "];
const EXTRUDER_PREFIX: &str = "AFC_extruder ";
/// Configuration sections are lowercased in `configfile.settings`.
const EXTRUDER_SECTION: &str = "afc_extruder ";
const HUB_PREFIX: &str = "AFC_hub ";
const BUFFER_PREFIX: &str = "AFC_buffer ";
/// Section prefixes of lanes in `configfile.settings` (lowercased like every section there).
const LANE_SECTIONS: [&str; 2] = [STEPPER_LANE_SECTION, "afc_lane "];
const HUB_SECTION: &str = "afc_hub ";
const AFC_FIELDS: [&str; 7] =
    ["current_load", "current_state", "error_state", "quiet_mode", "bypass_state", "td1_present", "lanes"];
/// The virtual bypass switch AFC creates without a hardware `bypass` sensor (`AFC.py` L447-452, `AFC_utils.py` L42-90):
/// a Klipper filament switch without a section of its own. With `enable_sensors_in_gui: False` its object is renamed
/// with a leading underscore (L82-86); the G-code name stays `virtual_bypass`.
pub const VIRTUAL_BYPASS: &str = "virtual_bypass";
pub const VIRTUAL_BYPASS_OBJECT: &str = "filament_switch_sensor virtual_bypass";
const HIDDEN_VIRTUAL_BYPASS_OBJECT: &str = "_filament_switch_sensor virtual_bypass";
const LANE_FIELDS: [&str; 16] = [
    "unit",
    "extruder",
    "hub",
    "buffer",
    "map",
    "spool_id",
    "color",
    "material",
    "extruder_temp",
    "weight",
    "dist_hub",
    "load",
    "prep",
    "loaded_to_hub",
    "tool_loaded",
    "status",
];
const EXTRUDER_FIELDS: [&str; 6] =
    ["on_shuttle", "lane_loaded", "tool_start", "tool_start_status", "tool_end", "tool_end_status"];
const HUB_FIELDS: [&str; 2] = ["state", "afc_bowden_length"];
const BUFFER_FIELDS: [&str; 1] = ["state"];
/// The hub names that stand for no hub: the lane loads straight to the toolhead (`AFC_lane.py` L63).
const DIRECT_HUBS: [&str; 2] = ["direct", "direct_load"];
/// `pin_tool_start: buffer` lets the buffer stand in for the switch (`AFC_extruder.py` L291-301).
const BUFFER_AS_TOOL_START: &str = "buffer";

/// AFC with its lanes; `None` without the object `AFC`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AfcStatus {
    /// `current_state`: `Idle`, `Loading`, `ToolSwap`, … (`AFC.py` L57).
    pub state: String,
    pub error: bool,
    /// Quiet mode is on (`quiet_mode` of the status, always present; `AFC.py` L2553).
    pub quiet_mode: bool,
    /// The virtual bypass switch: `Some(state)` where AFC has it, with `state` the `bypass_state` of the status
    /// (`AFC.py` L2552; AFC switches it off itself while a lane is loaded, L863-866); `None` without it, also with a
    /// hardware `bypass` sensor.
    pub virtual_bypass: Option<bool>,
    /// The lane loaded into the toolhead (`current_load`).
    pub current_load: Option<String>,
    /// The lanes in the order of `AFC.lanes`.
    pub lanes: Vec<AfcLane>,
    /// The heads of AFC's own tool changer, in the order their lanes come; empty without one.
    pub heads: Vec<AfcHead>,
    /// AFC has more than one unit, so lanes are named with theirs.
    pub several_units: bool,
    /// The hubs the lanes name, with their switch.
    pub hubs: Vec<AfcHub>,
    /// The buffers the lanes name.
    pub buffers: Vec<AfcBuffer>,
    /// Every `AFC_extruder` the lanes name, with the sensors at the toolhead.
    pub extruders: Vec<AfcExtruder>,
    /// What `CALIBRATE_AFC` measures for each lane, in the order of `lanes`.
    pub calibration: Vec<LaneCalibration>,
}

/// The lengths of a lane's way that AFC calibrates (`CALIBRATE_AFC`, `AFC_functions.py` L2995 at 790e74d).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LaneCalibration {
    pub lane: String,
    /// From the lane to the hub in mm (`dist_hub`); a direct lane keeps its way to the toolhead there.
    pub lane_length: Option<f64>,
    /// From the hub to the toolhead in mm (`afc_bowden_length` of the hub); `None` for a direct lane.
    pub hub_length: Option<f64>,
    /// AFC measures the lane's whole way with `BOWDEN=`: it has no hub, or the hub has `use_dist_hub`
    /// (`AFC_lane.py` `is_direct_dist`).
    pub direct: bool,
    /// The lane has a `td1_device_id` (its own or its unit's) and AFC sees a TD-1 (`td1_present`).
    pub has_td1: bool,
    /// Calibrating the lane ejects its filament; the length is measured when it is put in again (ViViD,
    /// `AFC_vivid.py` L374-391).
    pub ejects: bool,
    /// The unit has nothing to calibrate (CFS, `AFC_CFS.py` L3267-3292).
    pub unsupported: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AfcLane {
    /// The lane's name (`lane1`), which its commands take as `LANE=`.
    pub name: String,
    /// The unit that carries the lane (`Turtle_1`).
    pub unit: String,
    /// The `AFC_extruder` the lane feeds (`extruder` in its status), which carries the toolhead sensors.
    pub afc_extruder: String,
    /// The Klipper extruder the lane feeds.
    pub extruder: String,
    /// The hub the lane runs through; `None` for a lane that loads straight to the toolhead (`hub: direct`).
    pub hub: Option<String>,
    /// The buffer on the lane's way (the lane's own, else its unit's; `AFC_lane.py` L628-641).
    pub buffer: Option<String>,
    /// The `T<n>` mapped to the lane, in the order of `map` (see [`compat::read_tools`]); empty without one.
    pub tools: Vec<usize>,
    pub spool_id: Option<u32>,
    pub color: Option<Rgba>,
    pub material: String,
    /// Grams left as AFC counts them down from the extruder's movement while the lane is in the tool
    /// (`AFC_lane.py` `update_remaining_weight`); from Spoolman when a spool is set, else AFC's 1000 g on load.
    pub weight: Option<f64>,
    /// The lane's own nozzle temperature in °C (`extruder_temp`: from Spoolman or `AFC_SET_SPOOL_TEMP`), if it has one.
    pub extruder_temp: Option<f64>,
    /// What AFC heats the nozzle to when it loads the lane outside a print (see [`load_temperature`]).
    pub load_temperature: f64,
    /// Filament sits in the lane (`prep` or `load`).
    pub filled: bool,
    /// The prep switch where the spool's filament enters; `None` without one (`prep:` in the section).
    pub prep: Option<bool>,
    /// The load switch at the lane's exit; `None` without one (`load:`).
    pub load: Option<bool>,
    /// The filament reaches the hub (`loaded_to_hub`).
    pub at_hub: bool,
    /// The filament is loaded into the toolhead (`tool_loaded`).
    pub in_tool: bool,
    /// `status`: `None`, `Loaded`, `Tooled`, … (`AFC_lane.py` L65).
    pub status: String,
}

impl AfcLane {
    /// The direction the lane moves its filament from `status` (`AFC_lane.py` L65-75): 1 towards the toolhead, -1 back,
    /// 0 at rest.
    pub fn direction(&self) -> i32 {
        match self.status.as_str() {
            "Tool Loading" | "HUB Loading" => 1,
            "Tool Unloading" | "Ejecting" => -1,
            _ => 0,
        }
    }
}

/// A hub of AFC; `switch` is `None` for a virtual hub, which has no switch of its own (`switch_pin: virtual`,
/// `AFC_hub.py` L58-66).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AfcHub {
    pub name: String,
    pub switch: Option<bool>,
}

/// The state AFC reports for a buffer (`AFC_buffer.py` L34-35): `Advancing` while its expanded switch is triggered
/// (the toolhead pulls, the lane feeds faster), `Trailing` while the compressed one is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BufferState {
    Advancing,
    Trailing,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AfcBuffer {
    pub name: String,
    pub state: BufferState,
}

/// An `AFC_extruder` with its switches at the toolhead; `None` where none is fitted. A `tool_start` of `buffer` is the
/// buffer standing in for the sensor, not a switch (`AFC_extruder.py` L291-301).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AfcExtruder {
    pub name: String,
    /// The switch before the extruder gears (`pin_tool_start`, `tool_start_status`).
    pub tool_start: Option<bool>,
    /// The switch after the extruder gears (`pin_tool_end`, `tool_end_status`).
    pub tool_end: Option<bool>,
}

/// A head of AFC's tool changer: an `AFC_extruder` with `toolchanger_unit`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AfcHead {
    /// The name of the `AFC_extruder` (`e0`).
    pub name: String,
    pub extruder: String,
    /// The head sits on the carriage (`on_shuttle`).
    pub mounted: bool,
}

pub(super) fn subscribe(subscription: &mut Subscription) {
    subscription.add(AFC_OBJECT, Some(&AFC_FIELDS));
    subscription.add(HIDDEN_VIRTUAL_BYPASS_OBJECT, Some(&["enabled"]));
    for prefix in LANE_PREFIXES {
        subscription.add_each(prefix, Some(&LANE_FIELDS));
    }
    subscription.add_each(EXTRUDER_PREFIX, Some(&EXTRUDER_FIELDS));
    subscription.add_each(HUB_PREFIX, Some(&HUB_FIELDS));
    subscription.add_each(BUFFER_PREFIX, Some(&BUFFER_FIELDS));
}

/// The object of the virtual bypass is there, under either name; a visible one with a section of its own is a
/// hardware sensor that merely carries the name.
fn has_virtual_bypass(store: &ObjectStore, settings: &Value) -> bool {
    store.object(HIDDEN_VIRTUAL_BYPASS_OBJECT).is_some()
        || (store.object(VIRTUAL_BYPASS_OBJECT).is_some() && section(settings, "", VIRTUAL_BYPASS_OBJECT).is_none())
}

pub(super) fn read_afc(store: &ObjectStore) -> Option<AfcStatus> {
    let afc = store.object(AFC_OBJECT)?;
    let settings = store.object("configfile").and_then(|configfile| configfile.get("settings")).unwrap_or(&Value::Null);
    let names = afc.get("lanes").and_then(Value::as_array).map_or_default(Vec::as_slice);
    let material_temps = read_material_temps(settings);
    let lanes: Vec<AfcLane> = names
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|name| read_lane(store, settings, &material_temps, name))
        .collect();
    let heads = read_heads(store, settings, &lanes);
    let calibration =
        lanes.iter().map(|lane| read_calibration(store, settings, flag(afc, "td1_present"), lane)).collect();
    let several_units = lanes.iter().any(|lane| lane.unit != lanes[0].unit);
    Some(AfcStatus {
        state: text(afc, "current_state").to_owned(),
        error: flag(afc, "error_state"),
        quiet_mode: flag(afc, "quiet_mode"),
        virtual_bypass: has_virtual_bypass(store, settings).then(|| flag(afc, "bypass_state")),
        current_load: Some(text(afc, "current_load")).filter(|lane| !lane.is_empty()).map(str::to_owned),
        hubs: distinct(lanes.iter().filter_map(|lane| lane.hub.as_deref()))
            .map(|hub| read_hub(store, settings, hub))
            .collect(),
        buffers: distinct(lanes.iter().filter_map(|lane| lane.buffer.as_deref()))
            .map(|buffer| read_buffer(store, buffer))
            .collect(),
        extruders: distinct(lanes.iter().map(|lane| lane.afc_extruder.as_str()))
            .map(|extruder| read_extruder(store, extruder))
            .collect(),
        lanes,
        heads,
        several_units,
        calibration,
    })
}

/// `names` without repeats, in the order they first come.
fn distinct<'a>(names: impl Iterator<Item = &'a str>) -> impl Iterator<Item = &'a str> {
    let mut seen: Vec<&str> = Vec::new();
    names.filter(move |name| {
        let new = !seen.contains(name);
        if new {
            seen.push(name);
        }
        new
    })
}

/// A lane reports nothing until AFC has finished starting up (`AFC_lane.py` L2183); such a lane is skipped.
fn read_lane(store: &ObjectStore, settings: &Value, material_temps: &[MaterialTemp], name: &str) -> Option<AfcLane> {
    let lane = LANE_PREFIXES.iter().find_map(|prefix| store.object(&format!("{prefix}{name}")))?;
    let afc_extruder = lane.get("extruder").and_then(Value::as_str)?;
    let section = LANE_SECTIONS.iter().find_map(|prefix| section(settings, prefix, name));
    // A switch exists where its pin is configured (`AFC_lane.py` L224-232); the lanes AFC creates for the heads of its
    // tool changer have no section and no switches of their own (`AFC_extruder.py` L327-332).
    let switch = |key: &str| section.filter(|section| !text(section, key).is_empty()).map(|_| flag(lane, key));
    let extruder = klipper_extruder(settings, afc_extruder);
    let min_extrude_temp = settings
        .get(&extruder)
        .and_then(|section| section.get("min_extrude_temp"))
        .and_then(Value::as_f64)
        .unwrap_or(DEFAULT_MIN_EXTRUDE_TEMP);
    let extruder_temp = lane.get("extruder_temp").and_then(Value::as_f64);
    let material = text(lane, "material");
    Some(AfcLane {
        name: name.to_owned(),
        unit: text(lane, "unit").to_owned(),
        afc_extruder: afc_extruder.to_owned(),
        load_temperature: load_temperature(extruder_temp, material, material_temps, min_extrude_temp),
        extruder_temp,
        extruder,
        hub: Some(text(lane, "hub")).filter(|hub| !hub.is_empty() && !DIRECT_HUBS.contains(hub)).map(str::to_owned),
        buffer: Some(text(lane, "buffer")).filter(|buffer| !buffer.is_empty()).map(str::to_owned),
        tools: compat::read_tools(lane),
        spool_id: count(lane, "spool_id"),
        color: color::parse_hex(text(lane, "color")),
        material: material.to_owned(),
        weight: lane.get("weight").and_then(Value::as_f64),
        filled: flag(lane, "prep") || flag(lane, "load"),
        prep: switch("prep"),
        load: switch("load"),
        at_hub: flag(lane, "loaded_to_hub"),
        in_tool: flag(lane, "tool_loaded"),
        status: text(lane, "status").to_owned(),
    })
}

pub(super) fn is_stepper_lane(object: &str) -> bool {
    object.starts_with(STEPPER_LANE_PREFIX)
}

/// The drive of the lane behind `object`; `None` for a lane without a motor of its own (`step_pin`) or a configured
/// rotation distance.
pub(super) fn lane_drive(settings: &Value, object: &str) -> Option<LaneDrive> {
    let lane = object.strip_prefix(STEPPER_LANE_PREFIX)?;
    let options = section(settings, STEPPER_LANE_SECTION, lane)?;
    options.get("step_pin")?;
    Some(LaneDrive {
        lane: lane.to_owned(),
        section: object.to_owned(),
        rotation_distance: options.get("rotation_distance")?.as_f64()?,
    })
}

fn read_calibration(store: &ObjectStore, settings: &Value, td1_present: bool, lane: &AfcLane) -> LaneCalibration {
    let length = |object: Option<&Value>, field: &str| object?.get(field).and_then(Value::as_f64);
    let object = LANE_PREFIXES.iter().find_map(|prefix| store.object(&format!("{prefix}{}", lane.name)));
    let hub = lane.hub.as_deref();
    let hub_object = hub.and_then(|hub| store.object(&format!("{HUB_PREFIX}{hub}")));
    let uses_lane_length =
        hub.and_then(|hub| section(settings, HUB_SECTION, hub)).is_some_and(|hub| flag(hub, "use_dist_hub"));
    let unit = unit_section(settings, &lane.unit);
    let own = LANE_SECTIONS.iter().find_map(|prefix| section(settings, prefix, &lane.name));
    let names_td1 = [own, unit.map(|(_, unit)| unit)]
        .into_iter()
        .flatten()
        .any(|section| !text(section, "td1_device_id").is_empty());
    let is_kind = |kind: &str| unit.is_some_and(|(found, _)| found == kind);
    LaneCalibration {
        lane: lane.name.clone(),
        lane_length: length(object, "dist_hub"),
        hub_length: length(hub_object, "afc_bowden_length").filter(|_| !uses_lane_length),
        direct: hub.is_none() || uses_lane_length,
        has_td1: td1_present && names_td1,
        ejects: is_kind("afc_vivid"),
        unsupported: is_kind("afc_cfs"),
    }
}

/// The section of a unit (`[AFC_BoxTurtle Turtle_1]`, `[AFC_vivid …]`) with its kind in lower case.
fn unit_section<'a>(settings: &'a Value, unit: &str) -> Option<(&'a str, &'a Value)> {
    const NO_UNITS: [&str; 5] = ["afc_stepper", "afc_lane", "afc_hub", "afc_extruder", "afc_buffer"];
    settings.as_object()?.iter().find_map(|(name, options)| {
        let (kind, instance) = name.split_once(' ')?;
        (kind.starts_with("afc_") && !NO_UNITS.contains(&kind) && instance.eq_ignore_ascii_case(unit))
            .then_some((kind, options))
    })
}

/// One entry of AFC's `default_material_temps` (`PLA:210`, `default: 235`), the key lowercased.
#[derive(Debug, Clone, PartialEq)]
struct MaterialTemp {
    key: String,
    temperature: f64,
}

/// `default_material_temps` of `[AFC]`; Klipper lists the default (`AFC.py` L161-162) when the option is not set.
fn read_material_temps(settings: &Value) -> Vec<MaterialTemp> {
    let entries = settings.get("afc").and_then(|afc| afc.get("default_material_temps")).and_then(Value::as_array);
    entries
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(|entry| {
            let (key, temperature) = entry.split_once(':')?;
            Some(MaterialTemp { key: key.trim().to_lowercase(), temperature: temperature.trim().parse().ok()? })
        })
        .collect()
}

/// The nozzle temperature AFC loads a lane at outside a print, as `AFC._get_default_material_temps` (`AFC.py`,
/// main 2026-11) picks it: the lane's own above `min_extrude_temp`, else the first entry of the table whose key is part
/// of the material (case aside), else the entry `default`, else `min_extrude_temp` + 5.
fn load_temperature(own: Option<f64>, material: &str, table: &[MaterialTemp], min_extrude_temp: f64) -> f64 {
    const ABOVE_MIN_EXTRUDE_C: f64 = 5.0;
    if let Some(own) = own.filter(|own| *own > min_extrude_temp) {
        return own;
    }
    let material = material.trim().to_lowercase();
    let by_material = table.iter().find(|entry| !material.is_empty() && material.contains(&entry.key));
    let by_default = || table.iter().find(|entry| entry.key.contains("default"));
    by_material.or_else(by_default).map_or(min_extrude_temp + ABOVE_MIN_EXTRUDE_C, |entry| entry.temperature)
}

/// A hub with its switch; a virtual hub (`switch_pin: virtual`) or one whose section is unknown has none.
fn read_hub(store: &ObjectStore, settings: &Value, name: &str) -> AfcHub {
    let pin = section(settings, HUB_SECTION, name).map(|section| text(section, "switch_pin"));
    let object = store.object(&format!("{HUB_PREFIX}{name}")).unwrap_or(&Value::Null);
    let switch = pin.filter(|pin| !pin.is_empty() && *pin != "virtual").map(|_| flag(object, "state"));
    AfcHub { name: name.to_owned(), switch }
}

fn read_buffer(store: &ObjectStore, name: &str) -> AfcBuffer {
    let object = store.object(&format!("{BUFFER_PREFIX}{name}")).unwrap_or(&Value::Null);
    let state = match text(object, "state") {
        "Advancing" => BufferState::Advancing,
        "Trailing" => BufferState::Trailing,
        _ => BufferState::Unknown,
    };
    AfcBuffer { name: name.to_owned(), state }
}

/// The switches at the toolhead from the status: `tool_start` and `tool_end` hold the pin, `null` without one.
fn read_extruder(store: &ObjectStore, name: &str) -> AfcExtruder {
    let object = store.object(&format!("{EXTRUDER_PREFIX}{name}")).unwrap_or(&Value::Null);
    let switch = |pin: &str, state: &str| {
        let pin = text(object, pin);
        (!pin.is_empty() && pin != BUFFER_AS_TOOL_START).then(|| flag(object, state))
    };
    AfcExtruder {
        name: name.to_owned(),
        tool_start: switch("tool_start", "tool_start_status"),
        tool_end: switch("tool_end", "tool_end_status"),
    }
}

/// A slicer tool and the lane AFC feeds it from (`map` of the lane).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolLane {
    pub tool: usize,
    pub lane: String,
}

/// A lane whose filament AFC can pull back until its hub is clear (`AFC_LANE_RESET`), and what AFC would refuse now
/// (`AFC_functions.py` L3375-3387 at v1.3.0, in this order).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubReturn {
    pub lane: String,
    /// The unit of the lane where AFC has several, else `None`.
    pub unit: Option<String>,
    /// The hub's switch sees no filament, so there is nothing to pull back ("Hub is already clear while trying to
    /// reset '…'").
    pub hub_clear: bool,
    /// The lane loaded in the toolhead, which AFC wants unloaded first ("Toolhead is loaded with '…', unload or check
    /// sensor before resetting lane"). A hint only: AFC stops by itself (before v1.3.0 it went on, AFC#903).
    pub tool_loaded: Option<String>,
}

/// `current_state` while AFC moves nothing (`AFC.py` `State.IDLE`).
const STATE_IDLE: &str = "Idle";

impl AfcStatus {
    /// AFC loads, unloads or changes nothing right now and is not in its error state.
    pub fn is_at_rest(&self) -> bool {
        self.state == STATE_IDLE && !self.error
    }

    pub fn lane(&self, name: &str) -> Option<&AfcLane> {
        self.lanes.iter().find(|lane| lane.name == name)
    }

    /// The lane mapped to `T<tool>`.
    pub fn lane_of_tool(&self, tool: usize) -> Option<&AfcLane> {
        self.lanes.iter().find(|lane| lane.tools.contains(&tool))
    }

    pub fn hub(&self, name: &str) -> Option<&AfcHub> {
        self.hubs.iter().find(|hub| hub.name == name)
    }

    pub fn buffer(&self, name: &str) -> Option<&AfcBuffer> {
        self.buffers.iter().find(|buffer| buffer.name == name)
    }

    pub fn extruder(&self, name: &str) -> Option<&AfcExtruder> {
        self.extruders.iter().find(|extruder| extruder.name == name)
    }

    /// The tools AFC maps to its lanes, one entry per tool, by tool number; a lane without `map` has none, one with
    /// multiple mapping several. AFC keeps one lane per tool (`tool_cmds`, `AFC_functions.py` L433 at main dd4adc8).
    pub fn tool_lanes(&self) -> Vec<ToolLane> {
        let mut tools: Vec<ToolLane> = self
            .lanes
            .iter()
            .flat_map(|lane| lane.tools.iter().map(|&tool| ToolLane { tool, lane: lane.name.clone() }))
            .collect();
        tools.sort_by_key(|entry| entry.tool);
        tools
    }

    /// The lanes `AFC_LANE_RESET` can pull back, as AFC's own prompt `AFC_RESET` offers them: filament at the load
    /// switch (`AFC_functions.py` L1617-1626; without a load pin AFC counts the lane as loaded, `AFC_lane.py` L229-233).
    /// A lane without a hub (`hub: direct`) is left out: its stand-in hub is always clear, so AFC always refuses
    /// (`AFC_lane.py` L611-615). With a virtual hub (`switch_pin: virtual`) the status `load` is `loaded_to_hub`
    /// instead of the switch (`AFC_lane.py` L1093-1103).
    pub fn hub_returns(&self) -> Vec<HubReturn> {
        self.lanes
            .iter()
            .filter(|lane| lane.load.unwrap_or(true))
            .filter_map(|lane| {
                let hub = lane.hub.as_deref()?;
                Some(HubReturn {
                    lane: lane.name.clone(),
                    unit: self.several_units.then(|| lane.unit.clone()),
                    hub_clear: self.hub(hub).and_then(|hub| hub.switch) == Some(false),
                    tool_loaded: self.current_load.clone(),
                })
            })
            .collect()
    }

    /// Where the switch sensor `name` (a Klipper object without its kind) sits, if AFC creates it for its lanes, hubs,
    /// buffers and toolheads (`AFC_utils.py` L42-90, `<lane>_prep`, `<hub>_Hub`, …); such sensors belong to its view,
    /// not to the printer's list of sensors.
    pub fn sensor_site(&self, name: &str) -> Option<AfcSensorSite> {
        let of = |owner: &str, suffixes: &[&str]| {
            let rest = name.strip_prefix(owner)?.strip_prefix('_')?;
            suffixes.iter().position(|suffix| *suffix == rest)
        };
        let lane = self.lanes.iter().enumerate().find_map(|(index, lane)| {
            of(&lane.name, &["prep", "load"]).map(|side| AfcSensorSite::Lane { index, exit: side == 1 })
        });
        let hub =
            || self.hubs.iter().find_map(|hub| of(&hub.name, &["Hub"]).map(|_| AfcSensorSite::Hub(hub.name.clone())));
        let buffer = || {
            self.buffers.iter().find_map(|buffer| {
                of(&buffer.name, &["expanded", "compressed"])
                    .map(|side| AfcSensorSite::Buffer { name: buffer.name.clone(), compressed: side == 1 })
            })
        };
        let toolhead = || {
            self.extruders.iter().find_map(|extruder| {
                of(&extruder.name, &["tool_start", "tool_end"])
                    .map(|side| AfcSensorSite::Toolhead { extruder: extruder.name.clone(), end: side == 1 })
            })
        };
        lane.or_else(hub).or_else(buffer).or_else(toolhead)
    }
}

/// Where one of AFC's switch sensors sits, see [`AfcStatus::sensor_site`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfcSensorSite {
    /// `prep` at the lane's entry, `load` at its exit (`exit`); `index` is the lane's place in [`AfcStatus::lanes`].
    Lane {
        index: usize,
        exit: bool,
    },
    Hub(String),
    Buffer {
        name: String,
        compressed: bool,
    },
    /// `tool_start` before the extruder gears, `tool_end` (`end`) after them.
    Toolhead {
        extruder: String,
        end: bool,
    },
}

/// The Klipper extruder of an `AFC_extruder`: `extruder_name` in its section, else its own name.
fn klipper_extruder(settings: &Value, afc_extruder: &str) -> String {
    let section = section(settings, EXTRUDER_SECTION, afc_extruder);
    let configured = section.map(|section| text(section, "extruder_name")).filter(|name| !name.is_empty());
    configured.unwrap_or(afc_extruder).to_owned()
}

/// The `AFC_extruder`s that belong to a tool changer unit (`toolchanger_unit` in their section, `AFC_extruder.py`
/// L270), in the order of the lanes that feed them.
fn read_heads(store: &ObjectStore, settings: &Value, lanes: &[AfcLane]) -> Vec<AfcHead> {
    let mut heads: Vec<AfcHead> = Vec::new();
    let names = store.names().filter_map(|object| object.strip_prefix(EXTRUDER_PREFIX));
    let swappable = |name: &&str| {
        let section = section(settings, EXTRUDER_SECTION, name);
        section.is_some_and(|section| !text(section, "toolchanger_unit").is_empty())
    };
    for name in names.filter(swappable) {
        let object = store.object(&format!("{EXTRUDER_PREFIX}{name}")).unwrap_or(&Value::Null);
        heads.push(AfcHead {
            name: name.to_owned(),
            extruder: klipper_extruder(settings, name),
            mounted: flag(object, "on_shuttle"),
        });
    }
    let position = |head: &AfcHead| lanes.iter().position(|lane| lane.extruder == head.extruder).unwrap_or(usize::MAX);
    heads.sort_by_key(position);
    heads
}

/// Unloads the lane in the toolhead and loads `lane` (`CHANGE_TOOL`, `AFC.py` L2293-2330); runs in a print, too.
pub fn load_lane(lane: &str) -> String {
    format!("CHANGE_TOOL LANE={lane}")
}

/// Unloads `lane` from the toolhead back to its hub (`TOOL_UNLOAD`, `AFC.py` L1828-1850).
pub fn unload_lane(lane: &str) -> String {
    format!("TOOL_UNLOAD LANE={lane}")
}

/// Maps `T<tool>` to `lane`; the lane that had it gets the old tool of `lane` (`SET_MAP`, `AFC_spool.py` L147-185).
/// Moves nothing and is not refused while printing (AFC runs it itself on a runout).
pub fn map_tool(lane: &str, tool: usize) -> String {
    format!("SET_MAP LANE={lane} MAP=T{tool}")
}

/// Back to the tool map of the configuration and keeps the runout lanes (`command` from
/// [`compat::reset_tool_map_command`]).
pub fn reset_tool_map(command: &str) -> String {
    format!("{command} RUNOUT=no")
}

/// Measures the lengths of a lane's way (`cmd_CALIBRATE_AFC`, `AFC_functions.py` L2995 at 790e74d).
pub const CALIBRATE: &str = "CALIBRATE_AFC";
pub const LANE_RESET: &str = "AFC_LANE_RESET";
/// Moves a lane's own drive by `DISTANCE=` mm at AFC's speed; AFC refuses it while printing with an error line
/// (`cmd_LANE_MOVE`, `AFC.py` L1158-1205 at 790e74d).
pub const LANE_MOVE: &str = "LANE_MOVE";

/// Clears the error state and sets AFC idle; no resume (`RESET_FAILURE`, `AFC_error.py` L172-195).
pub const RESET_FAILURE: &str = "RESET_FAILURE";

/// Switches quiet mode on or off and keeps its speed (`AFC_QUIET_MODE ENABLE=<0|1>`, `AFC.py` L937-958 at 5ea84ea).
pub fn quiet_mode(enabled: bool) -> String {
    format!("AFC_QUIET_MODE ENABLE={}", u8::from(enabled))
}

/// Pulls the filament of `lane` back until the hub is clear (`AFC_LANE_RESET`, `AFC_functions.py` L3323-3438 at
/// v1.3.0).
pub fn reset_lane(lane: &str) -> String {
    format!("{LANE_RESET} LANE={lane}")
}

/// Docks the head on the shuttle of AFC's tool changer through its `custom_unselect`, else viesturz `UNSELECT_TOOL`
/// (`AFC_Toolchanger.py` L51-52, L153-190). Registered only with an `[AFC_Toolchanger]`; with `show_macros` (the
/// default, `AFC.py` L318) the name is a macro that calls `_AFC_UNSELECT_TOOL` (`AFC_functions.py` L869-893), so this
/// name works either way.
pub const DROP_HEAD: &str = "AFC_UNSELECT_TOOL";

/// Ejects the filament of `lane` out of the unit (`LANE_UNLOAD`, `AFC.py` L1321-1338); AFC refuses it while printing.
pub fn eject_lane(lane: &str) -> String {
    format!("LANE_UNLOAD LANE={lane}")
}

/// Material and colour of a lane (`SET_MATERIAL`, `SET_COLOR` with a hex code, `AFC_spool.py` L205-299), one line
/// each; an empty material is not sent. `SET_MATERIAL` keeps the lane's nozzle temperature (from Spoolman or
/// `AFC_SET_SPOOL_TEMP`), which then outranks AFC's `default_material_temps` (`AFC.py` `_get_default_material_temps`,
/// main 2026-11). So a new material clears it: 0 is below `min_extrude_temp`, and AFC takes the temperature of the
/// material from that table again (`AFC_spool.py` `cmd_AFC_SET_SPOOL_TEMP`, L120-150). The material must be one
/// G-code word ([`material_word`](crate::sources::material_word)).
pub fn set_filament(lane: &str, material: Option<&str>, color: Option<[u8; 3]>) -> Result<String, String> {
    let material = match material.filter(|material| !material.is_empty()) {
        Some(material) => Some(format!(
            "SET_MATERIAL LANE={lane} MATERIAL={}\n{}",
            crate::sources::material_word(material)?,
            set_temperature(lane, 0.0)
        )),
        None => None,
    };
    let color = color.map(|[red, green, blue]| format!("SET_COLOR LANE={lane} COLOR={red:02X}{green:02X}{blue:02X}"));
    Ok(material.into_iter().chain(color).collect::<Vec<_>>().join("\n"))
}

/// The lane's own nozzle temperature in whole °C (`AFC_SET_SPOOL_TEMP`, which takes an integer of at least 0).
pub fn set_temperature(lane: &str, celsius: f64) -> String {
    format!("AFC_SET_SPOOL_TEMP LANE={lane} EXTRUDER_TEMP={}", celsius.round().max(0.0))
}

/// `SET_SPOOL_ID` puts a spool into a lane; without `SPOOL_ID` it takes it out (`AFC_spool.py` L325). AFC refuses a
/// spool that another lane holds and only logs it.
pub fn assign_spool(lane: &str, spool_id: Option<u32>) -> String {
    match spool_id {
        Some(id) => format!("SET_SPOOL_ID LANE={lane} SPOOL_ID={id}"),
        None => format!("SET_SPOOL_ID LANE={lane}"),
    }
}

/// A ViViD as `templates/AFC_Vivid_1.cfg` (main dd4adc8) sets it up on a user's printer: `AFC_lane lane1` … `lane4` of
/// unit `Vivid_1` on `extruder`, through the hub `Vivid_1` with `switch_pin: virtual` and the buffer `Vivid_1_buffer`;
/// lane2 holds spool 5 (PLA, `#26A69A`), lane3 is empty. `maps` is the `map` each lane reports, `AFC.maps` lists the
/// tools of all of them (`AFC.py` L2957).
#[cfg(test)]
pub(crate) fn vivid_store(maps: [Value; 4]) -> ObjectStore {
    let tools: Vec<Value> = maps
        .iter()
        .flat_map(|map| match map {
            Value::Array(entries) => entries.clone(),
            Value::String(_) => vec![map.clone()],
            _ => Vec::new(),
        })
        .collect();
    let mut objects = serde_json::json!({
        "AFC": { "current_load": null, "current_state": "Idle", "error_state": false, "quiet_mode": false,
                 "bypass_state": false, "units": ["Vivid_1"], "lanes": ["lane1", "lane2", "lane3", "lane4"],
                 "maps": tools, "extruders": ["extruder"], "hubs": ["Vivid_1"], "buffers": ["Vivid_1_buffer"] },
        "AFC_extruder extruder": { "tool_start": "buffer", "tool_start_status": false, "tool_end": null,
                                   "tool_end_status": false, "lane_loaded": null },
        "AFC_hub Vivid_1": { "state": false },
        "AFC_buffer Vivid_1_buffer": { "state": "Trailing" },
        "configfile": { "settings": {
            "afc_hub vivid_1": { "switch_pin": "virtual" },
            "afc_extruder extruder": { "pin_tool_start": "buffer" },
            "extruder": { "min_extrude_temp": 170.0 },
        } },
    });
    for (index, map) in maps.into_iter().enumerate() {
        let number = index + 1;
        let filled = number != 3;
        let spool_id = if number == 2 { serde_json::json!(5) } else { Value::Null };
        let color = if number == 2 { "#26A69A" } else { "" };
        objects[format!("AFC_lane lane{number}")] = serde_json::json!({
            "name": format!("lane{number}"), "unit": "Vivid_1", "hub": "Vivid_1", "extruder": "extruder",
            "buffer": "Vivid_1_buffer", "lane": number, "map": map, "current_map": "", "load": filled,
            "prep": filled, "tool_loaded": false, "loaded_to_hub": false, "material": if filled { "PLA" } else { "" },
            "spool_id": spool_id, "color": color, "weight": 1000.0, "extruder_temp": null,
            "status": if filled { "Loaded" } else { "None" },
        });
    }
    let mut store = ObjectStore::default();
    store.replace(&objects);
    store
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn store(status: Value) -> ObjectStore {
        let mut store = ObjectStore::default();
        store.replace(&status);
        store
    }

    /// A Box Turtle after `templates/AFC_Turtle_1.cfg`: four `AFC_stepper` lanes on `AFC_extruder extruder`, which has
    /// no `extruder_name`; lane4 has not reported yet. `map` is a single text, as AFC reported it before 2026-08-15.
    #[test]
    fn reads_the_lanes_of_a_box_turtle_with_the_one_in_use() {
        let lane = |map: &str, spool: Value, color: &str| {
            json!({ "unit": "Turtle_1", "extruder": "extruder", "map": map, "spool_id": spool, "color": color,
                    "material": "PLA", "load": true, "prep": true, "status": "Loaded" })
        };
        let store = store(json!({
            "AFC": { "current_load": "lane2", "current_state": "Idle", "error_state": false,
                     "quiet_mode": true, "lanes": ["lane1", "lane2", "lane3", "lane4"] },
            "AFC_stepper lane1": lane("T0", json!(3), "#FF0000"),
            "AFC_stepper lane2": lane("T1", json!(null), ""),
            "AFC_stepper lane3": { "unit": "Turtle_1", "extruder": "extruder", "map": null, "spool_id": null,
                                   "color": "", "material": "", "load": false, "prep": false, "status": "None" },
            "AFC_stepper lane4": {},
            "AFC_extruder extruder": { "on_shuttle": false, "lane_loaded": "lane2" },
            "configfile": { "settings": { "afc_extruder extruder": { "tool_stn": 72.0 } } },
        }));

        let afc = read_afc(&store).unwrap();

        assert_eq!(afc.current_load.as_deref(), Some("lane2"));
        assert!(afc.quiet_mode);
        assert_eq!(afc.lanes.iter().map(|lane| lane.name.as_str()).collect::<Vec<_>>(), ["lane1", "lane2", "lane3"]);
        assert_eq!(afc.lanes.iter().map(|lane| lane.tools.clone()).collect::<Vec<_>>(), [vec![0], vec![1], vec![]]);
        assert_eq!((afc.lanes[0].spool_id, afc.lanes[0].color), (Some(3), Some([255, 0, 0, 255])));
        assert_eq!(afc.lanes[0].extruder, "extruder");
        assert!(!afc.lanes[2].filled);
        assert!(afc.heads.is_empty() && !afc.several_units);
    }

    /// A Box Turtle with a TD-1, a lane without a hub and a ViViD (`AFC_vivid.py` L374-391).
    #[test]
    fn the_calibrated_lengths_come_from_lane_and_hub() {
        let lane = |unit: &str, hub: &str, length: f64| json!({ "unit": unit, "hub": hub, "extruder": "extruder", "dist_hub": length });
        let store = store(json!({
            "AFC": { "td1_present": true, "lanes": ["lane1", "lane2", "lane3"] },
            "AFC_stepper lane1": lane("Turtle_1", "Turtle_1", 80.0),
            "AFC_stepper lane2": lane("Turtle_1", "direct", 1500.0),
            "AFC_lane lane3": lane("Vivid_1", "Vivid_1", 60.0),
            "AFC_hub Turtle_1": { "state": false, "afc_bowden_length": 1200.0 },
            "configfile": { "settings": {
                "afc_boxturtle turtle_1": { "hub": "Turtle_1" },
                "afc_vivid vivid_1": {},
                "afc_hub turtle_1": { "use_dist_hub": false },
                "afc_stepper lane1": { "td1_device_id": "E6625877" },
                "afc_stepper lane2": {},
                "afc_lane lane3": {}
            } },
        }));

        let calibration = read_afc(&store).unwrap().calibration;

        let first = &calibration[0];
        assert_eq!((first.lane_length, first.hub_length), (Some(80.0), Some(1200.0)));
        assert!(first.has_td1 && !first.direct && !first.ejects);
        assert_eq!((calibration[1].lane_length, calibration[1].hub_length), (Some(1500.0), None));
        assert!(calibration[1].direct && !calibration[1].has_td1);
        assert!(calibration[2].ejects && !calibration[2].unsupported);
    }

    /// The virtual bypass is there under either object name and reports `bypass_state`; a section of its own (a
    /// hardware sensor) or no object at all means none.
    #[test]
    fn reads_the_virtual_bypass_under_either_name() {
        let read = |objects: Value| {
            let mut status = json!({ "AFC": { "bypass_state": true, "lanes": [] }, "configfile": { "settings": {} } });
            status.as_object_mut().unwrap().extend(objects.as_object().unwrap().clone());
            read_afc(&store(status)).unwrap().virtual_bypass
        };
        let switch = json!({ "enabled": true });

        assert_eq!(read(json!({ "filament_switch_sensor virtual_bypass": switch })), Some(true));
        assert_eq!(read(json!({ "_filament_switch_sensor virtual_bypass": switch })), Some(true));
        assert_eq!(read(json!({})), None);
        let hardware = json!({ "filament_switch_sensor virtual_bypass": switch,
                               "configfile": { "settings": { "filament_switch_sensor virtual_bypass": {} } } });
        assert_eq!(read(hardware), None);
    }

    /// AFC's tool changer after `templates/AFC_Hardware_U1.cfg`: each `AFC_extruder` with `toolchanger_unit` is a head
    /// with its own lane of the same name, on the Klipper extruder its `extruder_name` gives.
    #[test]
    fn the_extruders_of_a_toolchanger_unit_are_heads() {
        let head_lane = |extruder: &str, map: &str| {
            json!({ "unit": "Tools", "extruder": extruder, "map": map, "spool_id": null, "color": "",
                    "material": "", "load": true, "prep": true, "status": "Loaded" })
        };
        let section = |extruder: &str| json!({ "toolchanger_unit": "Tools", "extruder_name": extruder });
        let store = store(json!({
            "AFC": { "current_load": "e1", "current_state": "Idle", "error_state": false, "lanes": ["e0", "e1"] },
            "AFC_lane e0": head_lane("e0", "T0"),
            "AFC_lane e1": head_lane("e1", "T1"),
            "AFC_extruder e1": { "on_shuttle": true, "lane_loaded": "e1" },
            "AFC_extruder e0": { "on_shuttle": false, "lane_loaded": "e0" },
            "configfile": { "settings": { "afc_extruder e0": section("extruder"), "afc_extruder e1": section("extruder1") } },
        }));

        let afc = read_afc(&store).unwrap();

        assert_eq!(
            afc.heads,
            [
                AfcHead { name: "e0".into(), extruder: "extruder".into(), mounted: false },
                AfcHead { name: "e1".into(), extruder: "extruder1".into(), mounted: true },
            ]
        );
        assert_eq!(afc.lanes[1].extruder, "extruder1");
    }

    fn lane_tools(afc: &AfcStatus) -> Vec<Vec<usize>> {
        afc.lanes.iter().map(|lane| lane.tools.clone()).collect()
    }

    fn tool_map(afc: &AfcStatus) -> Vec<(usize, String)> {
        afc.tool_lanes().into_iter().map(|entry| (entry.tool, entry.lane)).collect()
    }

    /// Before `PREP` (2 s after start, `config/AFC.cfg` L122-128) AFC has assigned no `T<n>`: every `map` is `[]`.
    #[test]
    fn before_prep_no_lane_of_a_vivid_has_a_tool() {
        let afc = read_afc(&vivid_store([json!([]), json!([]), json!([]), json!([])])).unwrap();

        assert_eq!(afc.lanes.len(), 4);
        assert!(lane_tools(&afc).iter().all(Vec::is_empty));
        assert!(afc.tool_lanes().is_empty());
        assert_eq!(afc.lane_of_tool(1), None);
        assert_eq!(afc.hub("Vivid_1").map(|hub| hub.switch), Some(None), "virtual hub");
    }

    /// After `PREP` the status brings each lane's `map` as a list.
    #[test]
    fn after_prep_a_vivid_reports_its_map_as_a_list() {
        let mut store = vivid_store([json!([]), json!([]), json!([]), json!([])]);
        store.merge(&json!({
            "AFC_lane lane1": { "map": ["T0"] }, "AFC_lane lane2": { "map": ["T1"] },
            "AFC_lane lane3": { "map": ["T2"] }, "AFC_lane lane4": { "map": ["T3"] },
        }));

        let afc = read_afc(&store).unwrap();

        assert_eq!(lane_tools(&afc), [vec![0], vec![1], vec![2], vec![3]]);
        assert_eq!(afc.lane_of_tool(1).map(|lane| lane.name.as_str()), Some("lane2"));
    }

    /// With multiple mapping a lane carries several tools in AFC's order; each tool still has one lane.
    #[test]
    fn a_lane_with_multiple_mapping_stands_for_each_of_its_tools() {
        let store = vivid_store([json!(["T0", "T3"]), json!(["T1"]), json!(["T2"]), json!([])]);

        let afc = read_afc(&store).unwrap();

        assert_eq!(lane_tools(&afc), [vec![0, 3], vec![1], vec![2], vec![]]);
        assert_eq!(afc.lane_of_tool(3).map(|lane| lane.name.as_str()), Some("lane1"));
        let expected = [(0, "lane1"), (1, "lane2"), (2, "lane3"), (3, "lane1")];
        assert_eq!(tool_map(&afc), expected.map(|(tool, lane)| (tool, lane.to_owned())));
    }

    /// AFC's placeholder `NONE` (`AFC_spool.py` L849-851) and anything else that is not `T<n>` is no tool.
    #[test]
    fn map_entries_other_than_a_tool_command_are_skipped() {
        let store = vivid_store([json!(["NONE"]), json!(["T1", "lane2"]), json!("NONE"), json!(null)]);

        assert_eq!(lane_tools(&read_afc(&store).unwrap()), [vec![], vec![1], vec![], vec![]]);
    }

    #[test]
    fn the_tool_map_resets_under_the_name_klipper_lists() {
        assert_eq!(reset_tool_map(compat::RESET_MAPPING), "AFC_RESET_MAPPING RUNOUT=no");
        assert_eq!(reset_tool_map(compat::OLD_RESET_MAPPING), "RESET_AFC_MAPPING RUNOUT=no");
    }

    #[test]
    fn a_spool_goes_into_a_lane_and_comes_out_without_id() {
        assert_eq!(assign_spool("lane2", Some(7)), "SET_SPOOL_ID LANE=lane2 SPOOL_ID=7");
        assert_eq!(assign_spool("lane2", None), "SET_SPOOL_ID LANE=lane2");
    }

    #[test]
    fn the_temperature_of_a_lane_is_sent_in_whole_degrees() {
        assert_eq!(set_temperature("lane2", 214.6), "AFC_SET_SPOOL_TEMP LANE=lane2 EXTRUDER_TEMP=215");
        assert_eq!(set_temperature("lane2", 0.0), "AFC_SET_SPOOL_TEMP LANE=lane2 EXTRUDER_TEMP=0");
    }

    /// AFC's own default table (`AFC.py` L161-162), as Klipper lists it in `configfile.settings`.
    #[test]
    fn the_load_temperature_follows_the_lane_then_the_material_table_of_afc() {
        let lane = |extruder_temp: Value, material: &str| json!({ "unit": "Turtle_1", "extruder": "extruder", "material": material, "extruder_temp": extruder_temp });
        let read = |settings: Value| {
            let store = store(json!({
                "AFC": { "lanes": ["lane1", "lane2", "lane3", "lane4", "lane5"] },
                "AFC_stepper lane1": lane(json!(255), "ASA"),
                "AFC_stepper lane2": lane(json!(0), "pla+"),
                "AFC_stepper lane3": lane(json!(null), "PETG"),
                "AFC_stepper lane4": lane(json!(null), "PEEK"),
                "AFC_stepper lane5": lane(json!(null), ""),
                "configfile": { "settings": settings },
            }));
            read_afc(&store).unwrap().lanes.iter().map(|lane| lane.load_temperature).collect::<Vec<_>>()
        };
        let table = json!(["default: 235", "PLA:210", "PETG:240"]);

        assert_eq!(read(json!({ "afc": { "default_material_temps": table } })), [255.0, 210.0, 240.0, 235.0, 235.0]);
        let without_default = json!({ "afc": { "default_material_temps": ["PLA:210"] },
                                      "extruder": { "min_extrude_temp": 180.0 } });
        assert_eq!(read(without_default), [255.0, 210.0, 185.0, 185.0, 185.0]);
    }
}
