//! Happy Hare state from the Klipper objects `mmu` and `mmu_machine`.
//!
//! Field names and value ranges follow Happy Hare 4.1 (`mmu_sync_feedback.py`, `mmu_sensor_manager.py`) and were
//! checked against a real single-gate machine with a proportional sync-feedback buffer and no encoder.

mod calibration;
pub mod commands;
mod gates;
mod pause_timers;
mod sensors;
mod spoolman_mode;
mod sync_feedback;

pub use calibration::{
    GateValues, UnitCalibration, encoder_position, query_after_calibration, saved_values_of, saved_values_query,
    selected_gate, values_of_gate,
};
pub use gates::{BYPASS, BypassFilament, GateAvailability, LoadedFilament, MmuGate};
pub use pause_timers::PauseTimers;
pub use sensors::{MmuSensor, PathSensor, is_shown_by_mmu};
pub use spoolman_mode::SpoolmanMode;
pub use sync_feedback::{
    BufferSides, Emphasis, EncoderHeadroom, FlowGuard, FlowGuardReading, FlowGuardState, FlowGuardStatement,
    ORIGIN_ENCODER, ORIGIN_SYNC_FEEDBACK, ORIGIN_SYNC_FEEDBACK_CALIBRATED, SyncFeedback, SyncFeedbackState,
};

use super::compat::happy_hare as compat;
use super::fields::{count, flag, integer, section, text};
use super::klipper::NOZZLE_HEATER;
use super::objects::ObjectStore;
use super::subscription::Subscription;
use crate::sourced::Sourced;
use gates::{read_bypass_filament, read_gates, read_tool_to_gate};
use sensors::{listed_sensors, read_sensors};
use serde_json::Value;
use sync_feedback::{
    read_encoder_headroom, read_extreme_threshold, read_flow_rate, read_flowguard, read_sync_feedback,
};

/// The toolhead a unit names when its section has no `toolhead` (`mmu_unit.py` L462-463 at 7df830f).
const DEFAULT_TOOLHEAD: &str = "default";

/// Position of the selector servo (`mmu.selector.servo`, `mmu_linear_servo_selector.py`): up releases the filament,
/// down grips it, move holds it while the selector moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServoPosition {
    Up,
    Down,
    Move,
    Unknown,
}

impl ServoPosition {
    fn parse(text: &str) -> Self {
        match text {
            "Up" => Self::Up,
            "Down" => Self::Down,
            "Move" => Self::Move,
            _ => Self::Unknown,
        }
    }
}

/// Happy Hare's `action` while it moves nothing.
const ACTION_IDLE: &str = "Idle";
/// Happy Hare's `filament_pos` when it does not know (`FILAMENT_POS_UNKNOWN` in `mmu_constants.py`).
const FILAMENT_POS_UNKNOWN: i32 = -1;
/// Parked in the gate (`FILAMENT_POS_UNLOADED`).
const FILAMENT_POS_UNLOADED: i32 = 0;
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MmuStatus {
    /// `mmu_machine.happy_hare_version`, for example `4.1.0`; empty when not reported.
    pub version: String,
    pub enabled: bool,
    pub num_gates: usize,
    pub num_units: usize,
    /// Selected gate; -1 unknown, -2 bypass.
    pub gate: i32,
    /// Selected tool; -1 unknown, -2 bypass.
    pub tool: i32,
    pub action: String,
    pub operation: String,
    pub print_state: String,
    pub reason_for_pause: String,
    /// What to do about the pause (`pause_hint`, Happy Hare 4.2 and newer); empty before or outside a pause.
    pub pause_hint: String,
    pub filament: LoadedFilament,
    /// Where the filament of the selected gate is (`filament_pos`), see [`crate::domain::load_path`].
    pub filament_pos: i32,
    /// 1 loading, -1 unloading, 0 unknown.
    pub filament_direction: i32,
    /// Distance the filament has moved in mm, as Happy Hare counts it: the commanded position, which is already the end
    /// of a move while it runs and also follows the extruder while the gear is synced (`mmu_drive.py` v4.3.0 L176-178).
    pub filament_position: f64,
    /// Where the move under way has got to in mm; between MMU commands it holds where the last one ended
    /// (`mmu_controller.py` v4.3.0 L951, `mmu_drive.py` L181-204).
    pub filament_position_live: f64,
    /// 0 to 1 of the bowden while Happy Hare moves through it; `None` (Happy Hare: -1) otherwise.
    pub bowden_progress: Option<f64>,
    /// Where the filament's end is in the extruder, 0 at the gears to 1 at the nozzle; it holds between moves and is 1
    /// once loaded (`mmu_controller.py` v4.3.1 L1626-1661). `None` where it is not known and before Happy Hare 4.3.1.
    pub extruder_progress: Option<f64>,
    pub homed: bool,
    pub paused: bool,
    pub locked: bool,
    /// What runs out while the MMU holds the print.
    pub pause_timers: PauseTimers,
    /// Only selectors with a servo report it; `None` for the others.
    pub servo: Option<ServoPosition>,
    pub gates: Vec<MmuGate>,
    /// The filament Happy Hare keeps for the bypass while it is selected; `None` otherwise.
    pub bypass_filament: Option<BypassFilament>,
    /// The units of a multi-unit machine (`mmu_machine.unit_<n>`), in order; empty when Happy Hare does not report
    /// them (before version 4), in which case all gates form one unit.
    pub units: Vec<MmuUnit>,
    /// What each unit has calibrated; empty before Happy Hare 4.
    pub calibration: Vec<UnitCalibration>,
    /// Gate of each tool (`ttg_map`).
    pub tool_to_gate: Vec<usize>,
    /// EndlessSpool is on (`endless_spool_enabled`); the groups are in [`MmuGate::endless_spool_group`].
    pub endless_spool: bool,
    /// Happy Hare forms the EndlessSpool groups itself from material and colour; they cannot be set by hand.
    pub endless_spool_auto_groups: bool,
    /// How Happy Hare works with Spoolman (`spoolman_support`).
    pub spoolman: SpoolmanMode,
    /// Nozzle temperature in °C for a gate without one of its own (`default_extruder_temp` in `[mmu_parameters]`).
    pub default_extruder_temp: f64,
    pub sensors: Vec<MmuSensor>,
    pub sync_feedback: Option<SyncFeedback>,
    pub flowguard: Option<FlowGuard>,
    /// With an armed encoder: how far FlowGuard is from tripping on it.
    pub encoder_headroom: Option<EncoderHeadroom>,
    /// What the encoder of the selected gate has counted in mm (`encoder_pos`, `unit/mmu_encoder.py` `get_status`
    /// L471-473 at 9961fb4f); the difference of two readings is what it saw move.
    pub encoder_position: Option<f64>,
    /// Flow rate in percent: measured by the encoder, else estimated by the sync-feedback controller with a
    /// proportional sensor. `None` if neither exists.
    pub flow_rate: Option<Sourced<f64>>,
}

/// One unit of a Happy Hare machine: a run of gates that share a selector.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MmuUnit {
    /// The name of its `[mmu_unit <name>]` section; empty before Happy Hare 4.
    pub name: String,
    /// The name to show (`display_name`, else `name`).
    pub display_name: String,
    pub first_gate: usize,
    pub num_gates: usize,
    /// The Klipper extruder the unit feeds (`extruder_name` of its section, `extruder` by default).
    pub extruder: String,
    /// The `[mmu_toolhead <name>]` that owns the extruder and toolhead sensors on the unit's way (`toolhead`, `default`
    /// by default; `mmu_unit.py` L462-463 at 7df830f). Several units may name the same.
    pub toolhead: String,
    /// Where the toolhead sensor sits between the extruder gears (0) and the nozzle (1), from the distances of that
    /// section; `None` without usable distances.
    pub toolhead_sensor_at: Option<f64>,
    /// The `[mmu_buffer <name>]` on the unit's way (`buffer`), which owns the buffer sensors; `None` without one.
    pub buffer: Option<String>,
    /// The unit has the bypass (`mmu_machine.unit_<n>.has_bypass`; `mmu_unit.py` `has_bypass()`, and `mmu_machine.py`
    /// `unit_with_bypass` allows only one unit per machine).
    pub has_bypass: bool,
}

impl MmuStatus {
    /// Position in `units` of the unit that has the bypass; `None` if the units do not say (Happy Hare before 4, or a
    /// bypass without an owner before 4.3). Since 4.3 such a standalone bypass uses unit 0 for its drive, toolhead and
    /// sensors (`mmu_machine.py` v4.3.0 L179-186, PR #1714).
    pub fn bypass_unit(&self) -> Option<usize> {
        let owner = self.units.iter().position(|unit| unit.has_bypass);
        owner.or_else(|| {
            (compat::standalone_bypass_uses_first_unit(&self.version) && !self.units.is_empty()).then_some(0)
        })
    }

    /// Filament has left the gate, where Happy Hare refuses commands that need it parked (`check_if_loaded`,
    /// `mmu_base_command.py` L359-363).
    pub fn is_filament_loaded(&self) -> bool {
        ![FILAMENT_POS_UNLOADED, FILAMENT_POS_UNKNOWN].contains(&self.filament_pos)
    }

    /// Happy Hare unloads loaded filament before it checks another gate (and loads it again afterwards outside a
    /// print); checking the selected gate leaves it where it is.
    pub fn unloads_before_checking(&self, gate: usize) -> bool {
        self.filament != LoadedFilament::Unloaded && usize::try_from(self.gate) != Ok(gate)
    }
}

impl MmuUnit {
    pub fn contains(&self, gate: usize) -> bool {
        (self.first_gate..self.first_gate + self.num_gates).contains(&gate)
    }
}

/// `unit_0`, `unit_1`, … of `mmu_machine`; units that lack a gate range are skipped. The extruder of a unit is only in
/// the configuration (`mmu_unit.py`: `extruder_name`, read when the unit is set up, so `configfile.settings` has it).
fn read_units(machine: &Value, num_units: usize, settings: &Value) -> Vec<MmuUnit> {
    (0..num_units)
        .filter_map(|index| {
            let unit = machine.get(format!("unit_{index}"))?;
            let name = text(unit, "name");
            let display_name = Some(text(unit, "display_name")).filter(|shown| !shown.is_empty()).unwrap_or(name);
            let section = section(settings, "mmu_unit ", name);
            let option = |key: &str| section.map(|section| text(section, key)).filter(|value| !value.is_empty());
            let toolhead = option("toolhead").unwrap_or(DEFAULT_TOOLHEAD);
            Some(MmuUnit {
                name: name.to_owned(),
                display_name: display_name.to_owned(),
                first_gate: count(unit, "first_gate")?,
                num_gates: count(unit, "num_gates")?,
                extruder: option("extruder_name").unwrap_or(NOZZLE_HEATER).to_owned(),
                toolhead: toolhead.to_owned(),
                toolhead_sensor_at: read_toolhead_sensor_at(settings, toolhead),
                buffer: option("buffer").map(str::to_owned),
                has_bypass: flag(unit, "has_bypass"),
            })
        })
        .collect()
}

/// `toolhead_extruder_to_nozzle` and `toolhead_sensor_to_nozzle` of `[mmu_toolhead <name>]`
/// (`unit/mmu_toolhead_wrapper.py` v4.3.1 L41-42); a sensor outside the stretch is a wrong configuration.
fn read_toolhead_sensor_at(settings: &Value, toolhead: &str) -> Option<f64> {
    let section = section(settings, "mmu_toolhead ", toolhead)?;
    let distance = |key: &str| section.get(key).and_then(Value::as_f64);
    let (gears, sensor) = (distance("toolhead_extruder_to_nozzle")?, distance("toolhead_sensor_to_nozzle")?);
    (0.0 < sensor && sensor < gears).then_some(1.0 - sensor / gears)
}

/// A progress in percent as 0 to 1; `None` while Happy Hare reports -1 or lacks the field.
pub(super) fn read_progress(mmu: &Value, field: &str) -> Option<f64> {
    let percent = mmu.get(field).and_then(Value::as_f64).filter(|percent| *percent >= 0.0)?;
    Some((percent / 100.0).min(1.0))
}

/// The buffer on the way of the gate's unit; without a selected gate the first buffer there is.
fn buffer_of_gate(units: &[MmuUnit], gate: i32) -> Option<&str> {
    let holds_gate = |unit: &&MmuUnit| {
        usize::try_from(gate).is_ok_and(|gate| (unit.first_gate..unit.first_gate + unit.num_gates).contains(&gate))
    };
    units
        .iter()
        .filter(holds_gate)
        .find_map(|unit| unit.buffer.as_deref())
        .or_else(|| units.iter().find_map(|unit| unit.buffer.as_deref()))
}

/// The name of the one `[mmu_buffer <name>]` section, for a machine whose units do not name a buffer.
fn only_buffer_section(settings: &Value) -> Option<String> {
    let mut names = settings.as_object()?.keys().filter_map(|section| section.strip_prefix("mmu_buffer "));
    let name = names.next()?;
    names.next().is_none().then(|| name.to_owned())
}

impl MmuStatus {
    /// The sensors to list on their own: neither the filament path draws them nor the buffer (sync feedback).
    pub fn listed_sensors(&self) -> Vec<&MmuSensor> {
        listed_sensors(&self.sensors, self.sync_feedback.is_some())
    }

    /// Happy Hare 4.1 or newer; the rest of this model relies on its field names.
    pub fn is_supported(&self) -> bool {
        compat::is_supported(&self.version)
    }

    /// A gate holding a multi-colour spool gets its first colour; see [`compat::gate_takes_first_of_multi_colour`].
    pub fn gate_takes_first_of_multi_colour(&self) -> bool {
        compat::gate_takes_first_of_multi_colour(&self.version)
    }

    /// Happy Hare has the say (loading, the reason of a pause, the lanes, its own sensors) only while it is enabled
    /// and supported; otherwise the printer counts as one without it.
    pub fn is_in_charge(&self) -> bool {
        self.enabled && self.is_supported()
    }

    /// Enabled, but older than the oldest supported version: worth a notice instead of its view.
    pub fn is_too_old(&self) -> bool {
        self.enabled && !self.is_supported()
    }

    /// Happy Hare moves nothing right now (`action` `Idle`, `mmu_controller.py` `_get_action_string`).
    pub fn is_at_rest(&self) -> bool {
        self.action == ACTION_IDLE
    }

    pub fn bypass_selected(&self) -> bool {
        self.gate == BYPASS
    }

    /// The EndlessSpool groups of all gates with `gate` moved to `group`; `None` if Happy Hare reports no groups.
    pub fn endless_spool_groups_with(&self, gate: usize, group: u32) -> Option<Vec<u32>> {
        self.gates
            .iter()
            .map(|other| if other.index == gate { Some(group) } else { other.endless_spool_group })
            .collect()
    }

    /// Material, colour and temperature of `gate` may be set by hand (see [`SpoolmanMode::gate_values_editable`]).
    pub fn gate_values_editable(&self, gate: &MmuGate) -> bool {
        self.spoolman.gate_values_editable(gate.spool_id.is_some())
    }
}

/// All fields: the filament view needs gates, sensors, buffer and FlowGuard, and Happy Hare adds fields over time.
pub(super) fn subscribe(subscription: &mut Subscription) {
    subscription.add("mmu", None);
    subscription.add("mmu_machine", None);
    // The first values only: see `calibration` why no change of them is ever reported.
    if subscription.has("mmu") {
        subscription.add("save_variables", Some(&["variables"]));
    }
}

/// `None` without Happy Hare (no `mmu` object).
pub(super) fn read_mmu(store: &ObjectStore) -> Option<MmuStatus> {
    let mmu = store.object("mmu")?;
    let machine = store.object("mmu_machine").unwrap_or(&Value::Null);
    let num_gates = count::<usize>(mmu, "num_gates").max(count(machine, "num_gates")).unwrap_or_default();
    let num_units = count::<usize>(machine, "num_units").unwrap_or_default().max(1);
    let sensors = read_sensors(mmu);
    let sync_feedback = read_sync_feedback(mmu, &sensors);
    let tool_to_gate = read_tool_to_gate(mmu);
    let settings = store.object("configfile").and_then(|configfile| configfile.get("settings")).unwrap_or(&Value::Null);
    let units = read_units(machine, num_units, settings);
    let gate = integer(mmu, "gate", -1);
    let mut flowguard = read_flowguard(mmu, &sensors);
    if let Some(flowguard) = flowguard.as_mut() {
        let buffer = buffer_of_gate(&units, gate).map(str::to_owned).or_else(|| only_buffer_section(settings));
        flowguard.extreme_threshold = buffer.and_then(|buffer| read_extreme_threshold(settings, &buffer, &sensors));
    }
    Some(MmuStatus {
        version: text(machine, "happy_hare_version").to_owned(),
        enabled: flag(mmu, "enabled"),
        num_gates,
        num_units,
        gate,
        tool: integer(mmu, "tool", -1),
        action: text(mmu, "action").to_owned(),
        operation: text(mmu, "operation").to_owned(),
        print_state: text(mmu, "print_state").to_owned(),
        reason_for_pause: text(mmu, "reason_for_pause").to_owned(),
        pause_hint: text(mmu, "pause_hint").to_owned(),
        filament: LoadedFilament::parse(text(mmu, "filament")),
        filament_pos: integer(mmu, "filament_pos", FILAMENT_POS_UNKNOWN),
        filament_direction: integer(mmu, "filament_direction", 0),
        filament_position: mmu.get("filament_position").and_then(Value::as_f64).unwrap_or_default(),
        filament_position_live: compat::read_live_filament_position(mmu),
        bowden_progress: compat::read_bowden_progress(mmu),
        extruder_progress: read_progress(mmu, "extruder_progress"),
        homed: flag(mmu, "is_homed"),
        paused: flag(mmu, "is_paused"),
        locked: flag(mmu, "is_locked"),
        pause_timers: PauseTimers::read(mmu, store.reactor_clock()),
        servo: mmu
            .get("selector")
            .and_then(|selector| selector.get("servo"))
            .and_then(Value::as_str)
            .map(ServoPosition::parse),
        gates: read_gates(mmu, num_gates, &tool_to_gate),
        bypass_filament: read_bypass_filament(mmu, gate),
        calibration: calibration::read_calibration(machine, settings, store.object("save_variables"), &units),
        units,
        tool_to_gate,
        endless_spool: flag(mmu, "endless_spool_enabled"),
        spoolman: SpoolmanMode::parse(text(mmu, "spoolman_support")),
        default_extruder_temp: read_default_extruder_temp(mmu, settings),
        endless_spool_auto_groups: read_endless_spool_auto_groups(mmu, settings),
        flow_rate: read_flow_rate(mmu, &sensors),
        flowguard,
        encoder_headroom: read_encoder_headroom(mmu),
        encoder_position: calibration::read_encoder_position(mmu),
        sensors,
        sync_feedback,
    })
}
/// Happy Hare's own default when `[mmu_parameters]` does not set it (`mmu_machine_parameters.py` v4.3.0 L55).
const DEFAULT_EXTRUDER_TEMP_C: f64 = 200.0;
/// The config section of Happy Hare's machine parameters, lower case as Klipper keys `configfile.settings`.
const PARAMETERS_SECTION: &str = "mmu_parameters";

fn read_default_extruder_temp(mmu: &Value, settings: &Value) -> f64 {
    effective_parameter(mmu, settings, "default_extruder_temp")
        .and_then(Value::as_f64)
        .unwrap_or(DEFAULT_EXTRUDER_TEMP_C)
}

/// `endless_spool_auto_groups` (Happy Hare 4.3, default 0): the groups follow material and colour of the gates and
/// `MMU_ENDLESS_SPOOL GROUPS=` is refused (`commands/mmu_endless_spool.py` v4.3.0 L84-88).
fn read_endless_spool_auto_groups(mmu: &Value, settings: &Value) -> bool {
    effective_parameter(mmu, settings, "endless_spool_auto_groups")
        .and_then(Value::as_i64)
        .is_some_and(|value| value != 0)
}

/// A `[mmu_parameters]` value as it applies now: a change at runtime (`mmu.config_changes`, since 4.3,
/// `mmu_base_parameters.py` v4.3.0 L475-495) wins over the configfile.
fn effective_parameter<'a>(mmu: &'a Value, settings: &'a Value, name: &str) -> Option<&'a Value> {
    let changed = mmu.get("config_changes").and_then(|changes| changes.get(PARAMETERS_SECTION)?.get(name));
    changed.or_else(|| settings.get(PARAMETERS_SECTION)?.get(name))
}

#[cfg(test)]
mod tests {
    use super::gates::gate_color;
    use super::*;
    use serde_json::json;

    fn store(status: Value) -> ObjectStore {
        let mut store = ObjectStore::default();
        store.replace(&status);
        store
    }

    #[test]
    fn reads_the_gate_range_of_every_unit() {
        let machine =
            json!({ "num_units": 2, "unit_0": { "first_gate": 0, "num_gates": 4 }, "unit_1": { "first_gate": 4 } });

        let units = read_units(&machine, 2, &Value::Null);

        let expected = MmuUnit {
            first_gate: 0,
            num_gates: 4,
            extruder: "extruder".into(),
            toolhead: "default".into(),
            ..MmuUnit::default()
        };
        assert_eq!(units, [expected]);
        assert!(units[0].contains(3) && !units[0].contains(4));
    }

    /// Two units after `mmu_machine.py` and `mmu_unit.py` (Happy Hare 4, commit 7df830f): the second feeds the head of
    /// `extruder1`, which only its configuration section tells (lowercased like every section in `configfile`).
    #[test]
    fn a_unit_feeds_the_extruder_of_its_configuration_section() {
        let machine = json!({
            "num_units": 2,
            "unit_0": { "name": "ercf", "display_name": "ERCF", "first_gate": 0, "num_gates": 4 },
            "unit_1": { "name": "Tradrack", "display_name": "", "first_gate": 4, "num_gates": 4 },
        });
        let settings = json!({
            "mmu_unit ercf": { "num_gates": 4 },
            "mmu_unit tradrack": { "extruder_name": "extruder1", "num_gates": 4 },
        });

        let units = read_units(&machine, 2, &settings);

        assert_eq!(
            units.iter().map(|unit| (unit.display_name.as_str(), unit.extruder.as_str())).collect::<Vec<_>>(),
            [("ERCF", "extruder"), ("Tradrack", "extruder1")]
        );
    }

    #[test]
    fn the_toolhead_sensor_sits_where_the_configured_distances_put_it() {
        let at = |gears: f64, sensor: f64| {
            let toolhead = json!({ "toolhead_extruder_to_nozzle": gears, "toolhead_sensor_to_nozzle": sensor });
            read_toolhead_sensor_at(&json!({ "mmu_toolhead t0": toolhead }), "T0")
        };

        assert_eq!(at(80.0, 60.0), Some(0.25));
        assert_eq!((at(60.0, 80.0), at(0.0, 0.0)), (None, None));
        assert_eq!(read_toolhead_sensor_at(&json!({ "mmu_toolhead t0": {} }), "t0"), None);
    }

    #[test]
    fn the_bypass_belongs_to_the_unit_that_reports_it() {
        let machine = json!({
            "num_units": 2,
            "unit_0": { "name": "ercf", "first_gate": 0, "num_gates": 4, "has_bypass": false },
            "unit_1": { "name": "tradrack", "first_gate": 4, "num_gates": 4, "has_bypass": true },
        });
        let units = read_units(&machine, 2, &Value::Null);
        let status = MmuStatus { units, ..MmuStatus::default() };

        assert_eq!(status.bypass_unit(), Some(1));
        assert_eq!(MmuStatus::default().bypass_unit(), None);
    }

    #[test]
    fn since_4_3_a_bypass_no_unit_owns_sits_on_unit_0() {
        let machine = json!({
            "num_units": 2,
            "unit_0": { "name": "ercf", "first_gate": 0, "num_gates": 4, "has_bypass": false },
            "unit_1": { "name": "tradrack", "first_gate": 4, "num_gates": 4, "has_bypass": false },
        });
        let units = read_units(&machine, 2, &Value::Null);
        let status =
            |version: &str| MmuStatus { version: version.into(), units: units.clone(), ..MmuStatus::default() };

        assert_eq!(status("4.3.0").bypass_unit(), Some(0));
        assert_eq!(status("4.2.0").bypass_unit(), None);
        assert_eq!(MmuStatus { version: "4.3.0".into(), ..MmuStatus::default() }.bypass_unit(), None);
    }

    /// `mmu` and `mmu_machine` of a real single-gate machine with a proportional buffer and no encoder (Happy Hare 4.1.0).
    fn single_gate_machine() -> ObjectStore {
        store(json!({
            "mmu": {
                "enabled": true, "num_gates": 1, "gate": 0, "tool": 0, "action": "Idle", "operation": "",
                "print_state": "initialized", "reason_for_pause": "", "filament": "Unloaded", "is_homed": true,
                "is_paused": false, "is_locked": false,
                "gate_status": [0], "gate_color": [""], "gate_color_rgb": [[0.0, 0.0, 0.0]],
                "gate_material": [""], "gate_filament_name": [""], "ttg_map": [0],
                "sensors": {
                    "mmu_entry": false, "mmu_exit": false, "filament_compression": false, "filament_tension": true,
                    "filament_proportional": false, "extruder": false, "toolhead": false,
                    "mmu_pre_gate": false, "mmu_gear": false
                },
                "sync_feedback_state": "inactive", "sync_feedback_enabled": 1,
                "sync_feedback_bias_raw": -1.0, "sync_feedback_bias_modelled": -1.0,
                "flowguard": { "trigger": "", "reason": "", "level": 0.0, "max_clog": 0.0, "max_tangle": 0.0,
                               "active": false, "enabled": true },
                "encoder": null
            },
            "mmu_machine": { "happy_hare_version": "4.1.0", "num_units": 1, "num_gates": 1 }
        }))
    }

    #[test]
    fn no_happy_hare_without_the_mmu_object() {
        assert_eq!(read_mmu(&store(json!({ "extruder": {} }))), None);
    }

    #[test]
    fn reads_a_single_gate_machine_with_a_buffer() {
        let mmu = read_mmu(&single_gate_machine()).unwrap();

        assert!(mmu.enabled && mmu.homed && !mmu.paused);
        assert_eq!((mmu.num_gates, mmu.num_units, mmu.gate, mmu.tool), (1, 1, 0, 0));
        assert_eq!(mmu.filament, LoadedFilament::Unloaded);
        assert_eq!(mmu.flow_rate, None);
        assert_eq!(
            mmu.gates,
            vec![MmuGate { index: 0, availability: GateAvailability::Empty, tools: vec![0], ..MmuGate::default() }]
        );
        assert_eq!(
            mmu.sync_feedback,
            Some(SyncFeedback {
                enabled: true,
                state: SyncFeedbackState::Inactive,
                bias: -1.0,
                sides: BufferSides::Both
            })
        );
        let flowguard = mmu.flowguard.unwrap();
        assert!(flowguard.enabled && !flowguard.active);
        assert_eq!(mmu.servo, None);
    }

    #[test]
    fn the_pause_hint_is_empty_before_happy_hare_4_2_and_read_after() {
        assert_eq!(read_mmu(&single_gate_machine()).unwrap().pause_hint, "");

        let with_hint = store(json!({
            "mmu": { "enabled": true, "pause_hint": "Check the nozzle, then RESUME" },
            "mmu_machine": { "happy_hare_version": "4.2.0" }
        }));
        assert_eq!(read_mmu(&with_hint).unwrap().pause_hint, "Check the nozzle, then RESUME");
    }

    #[test]
    fn a_servo_selector_reports_its_position() {
        // `mmu.selector` of an ERCF with `LinearServoSelector` (Happy Hare 4.1.0, 2026-10-28).
        let servo = |selector: Value| read_mmu(&store(json!({ "mmu": { "selector": selector } }))).unwrap().servo;

        assert_eq!(servo(json!({ "has_bypass": true, "servo": "Up" })), Some(ServoPosition::Up));
        assert_eq!(servo(json!({ "servo": "Down" })), Some(ServoPosition::Down));
        assert_eq!(servo(json!({ "servo": "Move" })), Some(ServoPosition::Move));
        assert_eq!(servo(json!({ "servo": "Unknown" })), Some(ServoPosition::Unknown));
        assert_eq!(servo(json!({ "has_bypass": false })), None);
    }

    #[test]
    fn only_happy_hare_4_1_or_newer_is_supported() {
        let with_version = |version: &str| {
            read_mmu(&store(json!({ "mmu": {}, "mmu_machine": { "happy_hare_version": version } }))).unwrap()
        };

        assert!(read_mmu(&single_gate_machine()).unwrap().is_supported());
        assert!(with_version("4.1.0").is_supported() && with_version("v4.10").is_supported());
        assert!(with_version("5.0").is_supported());
        assert!(!with_version("4.0.2").is_supported() && !with_version("3.4").is_supported());
        assert!(!with_version("").is_supported() && !with_version("beta").is_supported());
    }

    #[test]
    fn sensors_skip_the_legacy_names_and_keep_disabled_ones() {
        let sensors = read_mmu(&single_gate_machine()).unwrap().sensors;
        let names: Vec<&str> = sensors.iter().map(|sensor| sensor.name.as_str()).collect();

        assert!(!names.contains(&"mmu_pre_gate") && !names.contains(&"mmu_gear"));
        assert!(names.contains(&"mmu_entry") && names.contains(&"filament_proportional"));
        let tension = sensors.iter().find(|sensor| sensor.name == "filament_tension").unwrap();
        assert_eq!(tension.triggered, Some(true));

        let disabled = store(json!({ "mmu": { "sensors": { "toolhead": null } } }));
        assert_eq!(read_mmu(&disabled).unwrap().sensors, vec![MmuSensor { name: "toolhead".into(), triggered: None }]);
    }

    #[test]
    fn buffer_sensors_are_only_listed_without_sync_feedback_and_path_sensors_never() {
        let sensors = ["mmu_entry", "mmu_exit", "filament_tension", "filament_proportional", "toolhead"]
            .map(|name| MmuSensor { name: name.into(), triggered: Some(false) })
            .to_vec();
        let names = |sync_feedback| -> Vec<String> {
            let mmu = MmuStatus { sensors: sensors.clone(), sync_feedback, ..MmuStatus::default() };
            mmu.listed_sensors().iter().map(|sensor| sensor.name.clone()).collect()
        };

        assert!(names(Some(SyncFeedback::default())).is_empty(), "entry, exit and toolhead are on the filament path");
        assert_eq!(names(None), ["filament_tension", "filament_proportional"]);
    }

    #[test]
    fn a_gate_colour_keeps_the_alpha_of_gate_color() {
        let rgb = json!([[0.89, 0.12, 0.17]]);
        assert_eq!(gate_color("e31f2b80", rgb.get(0)), Some([227, 31, 43, 0x80]));
        assert_eq!(gate_color("e31f2b", rgb.get(0)), Some([227, 31, 43, 0xff]));
        assert_eq!(gate_color("red", rgb.get(0)), Some([227, 31, 43, 0xff]));
        assert_eq!(gate_color("", rgb.get(0)), None);
    }

    #[test]
    fn reads_gates_with_colours_and_tool_mapping() {
        let store = store(json!({
            "mmu": {
                "num_gates": 3, "gate": 1,
                "gate_status": [1, 2, -1], "gate_filament_name": ["Red PLA", "", "Blue"],
                "gate_material": ["PLA", "", "PETG"], "gate_color": ["red", "", "blue"],
                "gate_color_rgb": [[1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
                "ttg_map": [2, 0, 1]
            }
        }));

        let mmu = read_mmu(&store).unwrap();

        assert_eq!(mmu.gate, 1);
        assert_eq!(mmu.gates[0].availability, GateAvailability::Available);
        assert_eq!(mmu.gates[0].color, Some([255, 0, 0, 255]));
        assert_eq!(mmu.gates[0].tools, [1]);
        assert_eq!(mmu.gates[1].availability, GateAvailability::Buffered);
        assert_eq!(mmu.gates[1].color, None);
        assert_eq!(mmu.gates[2].availability, GateAvailability::Unknown);
        assert_eq!((mmu.gates[2].name.as_str(), mmu.gates[2].material.as_str()), ("Blue", "PETG"));
        assert_eq!(mmu.gates[2].tools, [0]);
    }

    #[test]
    fn bypass_is_reported_as_gate_minus_two() {
        let bypass = read_mmu(&store(json!({ "mmu": { "num_gates": 2, "gate": -2 } }))).unwrap();
        assert!(bypass.bypass_selected());
    }

    #[test]
    fn a_gate_knows_all_its_tools_and_its_endless_spool_group() {
        let mmu = read_mmu(&store(json!({ "mmu": {
            "num_gates": 3, "ttg_map": [0, 2, 0], "endless_spool_enabled": 1, "endless_spool_groups": [0, 1, 0]
        } })))
        .unwrap();

        let tools: Vec<Vec<usize>> = mmu.gates.iter().map(|gate| gate.tools.clone()).collect();
        assert_eq!(tools, [vec![0, 2], vec![], vec![1]]);
        assert!(mmu.endless_spool);
        assert_eq!(mmu.endless_spool_groups_with(1, 0), Some(vec![0, 0, 0]));
        let without_groups = read_mmu(&store(json!({ "mmu": { "num_gates": 2 } }))).unwrap();
        assert_eq!(without_groups.endless_spool_groups_with(0, 1), None);
    }

    #[test]
    fn buffer_states_follow_the_happy_hare_strings() {
        let state = |text: &str| {
            read_mmu(&store(json!({ "mmu": { "sync_feedback_state": text, "sync_feedback_bias_raw": 0.4 } })))
                .unwrap()
                .sync_feedback
                .unwrap()
        };

        assert_eq!(state("compressed").state, SyncFeedbackState::Compressed);
        assert_eq!(state("tension").state, SyncFeedbackState::Tension);
        assert_eq!(state("neutral").state, SyncFeedbackState::Neutral);
        assert_eq!(state("something else").state, SyncFeedbackState::Disabled);
        assert_eq!(state("neutral").bias, 0.4);
        assert_eq!(read_mmu(&store(json!({ "mmu": { "sync_feedback_state": null } }))).unwrap().sync_feedback, None);
    }

    #[test]
    fn the_big_switch_of_sync_feedback_is_a_bool_or_a_number() {
        let enabled = |value: Value| {
            let mmu = json!({ "mmu": { "sync_feedback_state": "neutral", "sync_feedback_enabled": value } });
            read_mmu(&store(mmu)).unwrap().sync_feedback.unwrap().enabled
        };

        assert!(enabled(json!(1)) && enabled(json!(true)));
        assert!(!enabled(json!(0)) && !enabled(json!(false)) && !enabled(Value::Null));
    }

    #[test]
    fn the_fitted_sensors_say_which_sides_the_buffer_measures() {
        let sides = |sensors: Value| {
            read_mmu(&store(json!({ "mmu": { "sync_feedback_state": "neutral", "sensors": sensors } })))
                .unwrap()
                .sync_feedback
                .unwrap()
                .sides
        };

        assert_eq!(sides(json!({ "filament_compression": false })), BufferSides::CompressionOnly);
        assert_eq!(sides(json!({ "filament_tension": true })), BufferSides::TensionOnly);
        assert_eq!(sides(json!({ "filament_compression": false, "filament_tension": false })), BufferSides::Both);
        assert_eq!(
            sides(json!({ "filament_compression": false, "filament_tension": null })),
            BufferSides::CompressionOnly
        );
        assert_eq!(
            sides(json!({ "filament_compression": false, "filament_tension": false, "filament_proportional": false })),
            BufferSides::Both
        );
    }

    #[test]
    fn the_headroom_is_read_from_an_armed_encoder_only() {
        let headroom =
            |encoder: Value| read_mmu(&store(json!({ "mmu": { "encoder": encoder } }))).unwrap().encoder_headroom;
        let armed = json!({ "enabled": true, "detection_mode": 2, "headroom": 7.5, "detection_length": 12.0 });

        assert_eq!(headroom(armed), Some(EncoderHeadroom { headroom: 7.5, detection_length: 12.0 }));
        assert_eq!(
            headroom(json!({ "enabled": false, "detection_mode": 2, "headroom": 7.5, "detection_length": 12.0 })),
            None
        );
        assert_eq!(
            headroom(json!({ "enabled": true, "detection_mode": 0, "headroom": 7.5, "detection_length": 12.0 })),
            None
        );
        assert_eq!(headroom(Value::Null), None);
    }

    #[test]
    fn the_tangle_threshold_is_known_while_tangle_prevention_can_work() {
        let threshold = |sensors: Value, enabled: bool| {
            read_mmu(&store(json!({ "mmu": {
                "sensors": sensors,
                "flowguard": { "enabled": true, "active": true, "level": -0.4 },
                "tangle_prevention": { "enabled": enabled, "boosted": false, "threshold": 0.3 }
            } })))
            .unwrap()
            .flowguard
            .unwrap()
            .tangle_threshold
        };

        assert_eq!(threshold(json!({ "filament_proportional": false }), true), Some(0.3));
        assert_eq!(threshold(json!({ "filament_proportional": false }), false), None);
        assert_eq!(threshold(json!({ "filament_tension": true }), true), None);
    }

    #[test]
    fn the_extreme_zones_come_from_the_section_of_the_buffer_on_the_gates_unit() {
        let threshold = |sensors: Value, gate: i32| {
            read_mmu(&store(json!({
                "mmu": { "gate": gate, "sensors": sensors, "flowguard": { "enabled": true } },
                "mmu_machine": { "num_units": 2,
                    "unit_0": { "name": "A", "first_gate": 0, "num_gates": 2 },
                    "unit_1": { "name": "B", "first_gate": 2, "num_gates": 2 } },
                "configfile": { "settings": {
                    "mmu_unit a": { "buffer": "Left" }, "mmu_unit b": { "buffer": "Right" },
                    "mmu_buffer left": { "analog_sensor_threshold": 0.8 },
                    "mmu_buffer right": { "analog_sensor_threshold": 0.95 }
                } }
            })))
            .unwrap()
            .flowguard
            .unwrap()
            .extreme_threshold
        };
        let proportional = json!({ "filament_proportional": false });

        assert_eq!(threshold(proportional.clone(), 0), Some(0.8));
        assert_eq!(threshold(proportional.clone(), 3), Some(0.95));
        assert_eq!(threshold(proportional, -1), Some(0.8));
        assert_eq!(threshold(json!({ "filament_tension": true }), 0), None);
    }

    #[test]
    fn the_default_extruder_temperature_comes_from_the_mmu_parameters() {
        let read = |settings: Value| {
            read_mmu(&store(json!({ "mmu": {}, "configfile": { "settings": settings } })))
                .unwrap()
                .default_extruder_temp
        };

        assert_eq!(read(json!({ "mmu_parameters": { "default_extruder_temp": 215.0 } })), 215.0);
        assert_eq!(read(json!({ "mmu_parameters": {} })), 200.0);
        assert_eq!(read(Value::Null), 200.0);
    }

    /// Happy Hare 4.3 lists runtime changes that differ from the configfile in `config_changes`; they apply now.
    #[test]
    fn a_runtime_change_of_a_parameter_wins_over_the_configfile() {
        let settings = json!({ "mmu_parameters": { "default_extruder_temp": 215.0, "endless_spool_auto_groups": 0 } });
        let read =
            |mmu: Value| read_mmu(&store(json!({ "mmu": mmu, "configfile": { "settings": settings } }))).unwrap();

        let from_file = read(json!({}));
        assert_eq!((from_file.default_extruder_temp, from_file.endless_spool_auto_groups), (215.0, false));
        let changed = read(json!({ "config_changes": {
            "mmu_parameters": { "default_extruder_temp": 230, "endless_spool_auto_groups": 1 }
        }}));
        assert_eq!((changed.default_extruder_temp, changed.endless_spool_auto_groups), (230.0, true));
    }

    #[test]
    fn a_machine_without_unit_sections_uses_its_only_buffer_section() {
        let read = |settings: Value| {
            read_mmu(&store(json!({
                "mmu": { "sensors": { "filament_proportional": false }, "flowguard": { "enabled": true } },
                "configfile": { "settings": settings }
            })))
            .unwrap()
            .flowguard
            .unwrap()
            .extreme_threshold
        };

        assert_eq!(read(json!({ "mmu_buffer buf": { "analog_sensor_threshold": 0.85 } })), Some(0.85));
        let two = json!({ "mmu_buffer a": { "analog_sensor_threshold": 0.8 }, "mmu_buffer b": {} });
        assert_eq!(read(two), None);
    }

    #[test]
    fn flow_rate_comes_from_the_encoder_dictionary() {
        let store = store(json!({ "mmu": { "encoder": { "flow_rate": 97.5, "encoder_pos": 12.0 } } }));
        assert_eq!(read_mmu(&store).unwrap().flow_rate, Some(Sourced::measured(97.5, ORIGIN_ENCODER)));
        assert_eq!(read_mmu(&store).unwrap().encoder_position, Some(12.0));
    }

    #[test]
    fn flow_rate_without_encoder_is_estimated_by_the_proportional_sensor() {
        let store = store(json!({ "mmu": {
            "encoder": null, "sensors": { "filament_proportional": false }, "sync_feedback_flow_rate": 93.4
        } }));
        assert_eq!(read_mmu(&store).unwrap().flow_rate, Some(Sourced::estimated(93.4, ORIGIN_SYNC_FEEDBACK)));
    }

    #[test]
    fn calibrated_flow_rate_wins_over_the_autotuned_one_and_may_exceed_100() {
        let store = store(json!({ "mmu": {
            "encoder": null, "sensors": { "filament_proportional": false },
            "sync_feedback_flow_rate": 100.0, "sync_feedback_flow_rate_calibrated": 101.3
        } }));
        assert_eq!(
            read_mmu(&store).unwrap().flow_rate,
            Some(Sourced::estimated(101.3, ORIGIN_SYNC_FEEDBACK_CALIBRATED))
        );
    }

    #[test]
    fn null_calibrated_flow_rate_falls_back_to_the_autotuned_one() {
        let store = store(json!({ "mmu": {
            "encoder": null, "sensors": { "filament_proportional": false },
            "sync_feedback_flow_rate": 93.4, "sync_feedback_flow_rate_calibrated": null
        } }));
        assert_eq!(read_mmu(&store).unwrap().flow_rate, Some(Sourced::estimated(93.4, ORIGIN_SYNC_FEEDBACK)));
    }

    #[test]
    fn encoder_flow_rate_wins_over_the_estimate() {
        let store = store(json!({ "mmu": {
            "encoder": { "flow_rate": 97.5 }, "sensors": { "filament_proportional": true },
            "sync_feedback_flow_rate": 93.4
        } }));
        assert_eq!(read_mmu(&store).unwrap().flow_rate, Some(Sourced::measured(97.5, ORIGIN_ENCODER)));
    }

    #[test]
    fn buffer_without_proportional_sensor_has_no_flow_rate() {
        // Happy Hare reports the initial 100 for tension/compression buffers, which is no estimate.
        let store = store(json!({ "mmu": {
            "sensors": { "filament_tension": true }, "sync_feedback_flow_rate": 100.0
        } }));
        assert_eq!(read_mmu(&store).unwrap().flow_rate, None);
    }

    #[test]
    fn disabled_proportional_sensor_has_no_flow_rate() {
        let store = store(json!({ "mmu": {
            "sensors": { "filament_proportional": null }, "sync_feedback_flow_rate": 100.0
        } }));
        assert_eq!(read_mmu(&store).unwrap().flow_rate, None);
    }

    #[test]
    fn flow_rate_is_missing_without_buffer() {
        let store = store(json!({ "mmu": {
            "sensors": { "filament_proportional": false }, "sync_feedback_flow_rate": null
        } }));
        assert_eq!(read_mmu(&store).unwrap().flow_rate, None);
    }

    #[test]
    fn the_sensors_of_happy_hare_are_told_apart_from_other_klipper_sensors() {
        assert!(is_shown_by_mmu("filament_switch_sensor mmu_entry_0"));
        assert!(is_shown_by_mmu("filament_switch_sensor filament_tension"));
        assert!(is_shown_by_mmu("filament_switch_sensor unit0:mmu_exit_1"));
        assert!(is_shown_by_mmu("filament_switch_sensor toolhead"));
        assert!(is_shown_by_mmu("filament_switch_sensor extruder"));
        assert!(!is_shown_by_mmu("filament_switch_sensor spool_runout"));
        assert!(!is_shown_by_mmu("filament_motion_sensor extruder_encoder"));
    }

    #[test]
    fn flowguard_state_is_one_word_where_a_trigger_wins() {
        let flowguard = |enabled, active, trigger: &str| FlowGuard {
            enabled,
            active,
            trigger: trigger.into(),
            ..FlowGuard::default()
        };

        assert_eq!(flowguard(false, true, "clog").state(), FlowGuardState::Off);
        assert_eq!(flowguard(true, true, "clog").state(), FlowGuardState::Triggered);
        assert_eq!(flowguard(true, true, "").state(), FlowGuardState::Monitoring);
        assert_eq!(flowguard(true, false, "").state(), FlowGuardState::Ready);
    }

    #[test]
    fn boosting_tangle_prevention_shows_between_trigger_and_monitoring() {
        let boosting = |trigger: &str| FlowGuard {
            enabled: true,
            active: true,
            boosting: true,
            trigger: trigger.into(),
            ..FlowGuard::default()
        };

        assert_eq!(boosting("").state(), FlowGuardState::Boosting);
        assert_eq!(boosting("tangle").state(), FlowGuardState::Triggered);
        assert_eq!(FlowGuard { boosting: true, ..FlowGuard::default() }.state(), FlowGuardState::Off);
    }

    #[test]
    fn the_boost_needs_the_switch_and_a_proportional_sensor() {
        let boosting = |sensors: Value, enabled: bool| {
            read_mmu(&store(json!({ "mmu": {
                "sensors": sensors,
                "flowguard": { "enabled": true, "active": true },
                "tangle_prevention": { "enabled": enabled, "active": true, "boosted": true, "threshold": 0.3 }
            } })))
            .unwrap()
            .flowguard
            .unwrap()
            .boosting
        };

        assert!(boosting(json!({ "filament_proportional": false }), true));
        assert!(!boosting(json!({ "filament_proportional": false }), false));
        assert!(!boosting(json!({ "filament_tension": true }), true));
    }

    #[test]
    fn reads_the_position_on_the_path_and_skips_disabled_sensors() {
        let mmu = read_mmu(&store(json!({ "mmu": {
            "filament_pos": 3, "filament_direction": 1, "filament_position": 412.6, "bowden_progress": 35.0,
            "extruder_progress": 0,
            "sensors": { "mmu_entry": true, "extruder": null }
        } })))
        .unwrap();

        assert_eq!((mmu.filament_pos, mmu.filament_direction, mmu.filament_position), (3, 1, 412.6));
        assert_eq!((mmu.bowden_progress, mmu.extruder_progress), (Some(0.35), Some(0.0)));
        assert_eq!(mmu.sensors.iter().find(|sensor| sensor.name == "extruder").unwrap().triggered, None);
        let unknown = read_mmu(&store(json!({ "mmu": { "bowden_progress": -1 } }))).unwrap();
        assert_eq!((unknown.filament_pos, unknown.bowden_progress), (-1, None));
    }

    #[test]
    fn reads_the_live_position_beside_the_commanded_one() {
        let mmu = read_mmu(&store(json!({ "mmu": { "filament_position": 1712.4, "filament_position_live": 412.65 } })))
            .unwrap();

        assert_eq!((mmu.filament_position, mmu.filament_position_live), (1712.4, 412.65));
    }

    /// `MMU_GATE_MAP BYPASS=1 NAME=Orange MATERIAL=petg COLOR=ff8000 TEMP=240` as `active_filament` reports it.
    #[test]
    fn reads_the_bypass_filament_only_while_the_bypass_is_selected() {
        let bypass_filament = json!({
            "filament_name": "Orange", "material": "PETG", "vendor": "Fake", "color": "ff8000", "td": null,
            "spool_id": -1, "temperature": 240
        });
        let read = |gate: i32, filament: &Value| {
            read_mmu(&store(json!({ "mmu": { "gate": gate, "active_filament": filament } }))).unwrap().bypass_filament
        };

        let filament = read(BYPASS, &bypass_filament).expect("the bypass carries a filament");
        assert_eq!((filament.name.as_str(), filament.material.as_str()), ("Orange", "PETG"));
        assert_eq!(
            (filament.color, filament.spool_id, filament.temperature),
            (Some([0xff, 0x80, 0, 0xff]), None, Some(240.0))
        );
        assert_eq!(read(1, &bypass_filament), None);
        assert_eq!(read(BYPASS, &json!({})), None);
        let named = read(BYPASS, &json!({ "color": "orange", "spool_id": 7 })).expect("colour and spool are known");
        assert_eq!((named.color, named.spool_id), (Some([0xff, 0xa5, 0, 0xff]), Some(7)));
        let without_field = read_mmu(&store(json!({ "mmu": { "gate": BYPASS } }))).unwrap();
        assert_eq!(without_field.bypass_filament, None);
    }

    #[test]
    fn the_pause_timers_need_the_eventtime_of_a_subscription() {
        let mmu = json!({ "hotend_off_time": 5600.0, "idle_timeout_time": null });
        let mut subscribed = ObjectStore::default();
        subscribed.replace_subscribed(&json!({ "eventtime": 5000.0, "status": { "mmu": mmu.clone() } }));

        let timers = read_mmu(&subscribed).unwrap().pause_timers;
        assert_eq!(timers.heater_off.map(|deadline| deadline.reactor_time), Some(5600.0));
        assert_eq!(timers.idle_timeout, None);
        assert_eq!(read_mmu(&store(json!({ "mmu": mmu }))).unwrap().pause_timers, PauseTimers::default());
    }

    /// The load path draws entry, exit, shared exit and the sensors at the extruder; the list shows the rest.
    #[test]
    fn the_sensors_on_the_path_are_not_listed_again() {
        let sensors = ["mmu_entry", "mmu_exit", "mmu_shared_exit", "extruder", "toolhead", "encoder"]
            .into_iter()
            .map(|name| MmuSensor { name: name.into(), triggered: Some(true) })
            .collect();
        let mmu = MmuStatus { sensors, ..MmuStatus::default() };

        let listed: Vec<&str> = mmu.listed_sensors().iter().map(|sensor| sensor.name.as_str()).collect();

        assert_eq!(listed, ["encoder"]);
    }

    #[test]
    fn checking_another_gate_unloads_loaded_filament_first() {
        let mmu = |filament, gate| MmuStatus { filament, gate, ..MmuStatus::default() };
        assert!(mmu(LoadedFilament::Loaded, 1).unloads_before_checking(2));
        assert!(!mmu(LoadedFilament::Loaded, 2).unloads_before_checking(2));
        assert!(!mmu(LoadedFilament::Unloaded, 1).unloads_before_checking(2));
        // The bypass is selected (-2): any gate is another one.
        assert!(mmu(LoadedFilament::Loaded, -2).unloads_before_checking(0));
    }
}
