//! Simulated AFC (ArmoredTurtle/AFC-Klipper-Add-On): the objects `AFC`, `AFC_stepper <lane>` or `AFC_lane <name>`,
//! `AFC_extruder <name>`, `AFC_hub <name>` and one unit object, with the values the plugin reports.
//!
//! Source: AFC-Klipper-Add-On at commit dd4adc8 (main, 2026-12-05; `extras/…`). Operations run without elapsed time like the Happy Hare
//! simulation: a tool change ends in the state `Idle` at once. AFC reports most of its problems as a log line
//! (`AFC_error(msg, pause=False)`) and not as a G-code error; the fake answers them with a G-code error.

use crate::gcode::{AfcCommand, Bound, CommandError, float_param};
use crate::machine::AfcLayout;
use crate::spoolman;
use serde_json::{Map, Value, json};

/// `AFC.spoolman` is the server URL of Moonraker's `[spoolman]` section (`AFC.py` L409, `AFC_utils.py` L444-454). The
/// fake has no such option; this is Spoolman's default port on the machine itself.
mod calibration;

const SPOOLMAN_SERVER: &str = "http://127.0.0.1:7912";

/// `AFCLaneState` (`AFC_lane.py` L65-76) as far as the fake reaches the values.
const LANE_NONE: &str = "None";
const LANE_LOADED: &str = "Loaded";
const LANE_TOOLED: &str = "Tooled";

/// Colours of `get_filament_status` (`AFC_functions.py` L564-571) with the defaults of `AFC.py` L186-191 run through
/// `HexConvert` (`AFC_functions.py` L812-826): `0,0.8,0,0` is `#00cc00`.
const STATUS_LED_IN_TOOL: &str = "#0000ff";
const STATUS_LED_READY: &str = "#00cc00";
const STATUS_LED_NOT_READY: &str = "#ff0000";

/// A log error reaches the console as `!! <message>` (`AFC_logger.py` L134-148 at 5ea84ea: `error` sends
/// `"!! {}".format(message)`).
const ERROR_PREFIX: &str = "!! ";
/// `rotation_distance` of the Box Turtle's lane steppers in the config, `lane1` first (assumed, a little apart so
/// that a lane cannot be taken for another).
const BOX_TURTLE_ROTATION_DISTANCE: [f64; 4] = [4.65, 4.68, 4.62, 4.66];
/// `long_moves_speed`, `short_moves_speed` and `quiet_moves_speed` by default in mm/s (`AFC.py` L265-268 at 790e74d),
/// and the length from which `LANE_MOVE` is a long move (L1199).
const LONG_MOVES_SPEED: f64 = 100.0;
const SHORT_MOVES_SPEED: f64 = 25.0;
const QUIET_MOVES_SPEED: f64 = 50.0;
const LONG_MOVE_FROM: f64 = 200.0;

/// A lane loaded without Spoolman data: `AFC_spool._set_values` logs "Defaulting weight to 1000 upon load" and takes
/// `default_material_type`, whose value (`PLA`) is assumed here.
const DEFAULT_LANE_WEIGHT: f64 = 1000.0;
const DEFAULT_MATERIAL_TYPE: &str = "PLA";
/// The weight AFC takes off a lane in the toolhead (`AFC_lane.py` `update_remaining_weight`): the volume of the
/// filament that passed (`filament_diameter` 1.75 mm) times `filament_density` (1.24 g/cm3). AFC does it every 10 s
/// (`UPDATE_WEIGHT_DELAY`); the fake does it with each step of the print, by the same formula.
const FILAMENT_DIAMETER: f64 = 1.75;
const FILAMENT_DENSITY: f64 = 1.24;

/// `initial_duration` of `[delayed_gcode afc_welcome]` (`config/AFC.cfg` L122-128), which runs `PREP`; Klipper counts it
/// from the moment the printer is ready. Simulated seconds, so the wall-clock delay is this divided by the time scale.
const PREP_DELAY: f64 = 2.0;
/// `AFC.get_status` `version` (`AFC.py` L63, L2934).
const AFC_VERSION: &str = "1.3.0";

/// `AFC_hub` values of the Box Turtle template (`templates/AFC_Turtle_1.cfg`, section `[AFC_hub Turtle_1]`).
const HUB_BOWDEN_LENGTH: f64 = 1725.0;

/// `AFC_Toolchanger` has the type `Toolchanger`, the Box Turtle `Box_Turtle` (`AFC_Toolchanger.py` L42,
/// `AFC_BoxTurtle.py` L33); `AFC.get_status` lists a unit as `<type> <name>` (`AFC.py` L2551-2556).
const BOX_TURTLE_UNIT: &str = "Turtle_1";
const BOX_TURTLE_TYPE: &str = "Box_Turtle";
const TOOLCHANGER_UNIT: &str = "Tools";
const TOOLCHANGER_TYPE: &str = "Toolchanger";
/// A tool changer lane has no hub switch: `hub` is `direct` (`AFC_extruder.py` L327-331).
const DIRECT_HUB: &str = "direct";

/// The TurtleNeck buffer of the Box Turtle: `AFC_buffer TN` of type `switched` (the default, `AFC_buffer.py` L47) with an
/// advance and a trailing switch (L97-108). The clone has no template with these pins for a Box Turtle; the name `TN`
/// is that of the AFC tests (`tests/test_AFC_buffer.py` L204) and the pins (`^Turtle_1:ADV`, `^Turtle_1:TRL`) follow the
/// pattern of `templates/AFC_Claymore_1-AFC_Lite.cfg` L106-107: a profile choice.
const BUFFER_NAME: &str = "TN";
const BUFFER_ADVANCE_PIN: &str = "^Turtle_1:ADV";
const BUFFER_TRAILING_PIN: &str = "^Turtle_1:TRL";
/// `pin_tool_end` of the Box Turtle head: a sensor after the extruder gears (`AFC_extruder.py` L227, optional; the
/// templates only have it as `#pin_tool_end: None`, `AFC_Hardware-AFC.cfg` L6). The pin itself is a profile choice.
const TOOL_END_PIN: &str = "^PG11";
/// `AFC_buffer.last_state` before any switch moved (`AFC_buffer.py` L54) and while the buffer feeds (L365).
const BUFFER_STATE_IDLE: &str = "Unknown";
const BUFFER_STATE_ADVANCING: &str = "Advancing";
/// The Klipper object of the switches of AFC (`AFC_utils.py` L55): `enable_sensors_in_gui: True` as in
/// `config/AFC.cfg` L15 shows them; with `False` the object is called `_filament_switch_sensor <name>` (L82-84).
const SWITCH_SENSOR: &str = "filament_switch_sensor";
/// The G-code name of AFC's virtual bypass switch (`AFC.py` L447-452).
pub const VIRTUAL_BYPASS: &str = "virtual_bypass";

/// Spoolman spools on the lanes at the start: the red PLA, the black ABS (the spool Moonraker has active at its start)
/// and the blue PLA.
const SPOOL_ON_FIRST_LANE: u32 = 1;
const SPOOL_ON_SECOND_LANE: u32 = 4;
const SPOOL_ON_THIRD_LANE: u32 = 3;
/// `dist_hub` of the Box Turtle lanes in the template; a lane without the option has 60 (`AFC_lane.py` L201).
const BOX_TURTLE_DIST_HUB: [f64; 4] = [155.0, 80.0, 90.0, 145.0];
const DEFAULT_DIST_HUB: f64 = 60.0;

#[derive(Debug, Clone)]
struct Lane {
    /// `rotation_distance` of `[AFC_stepper <name>]`; `None` for an `AFC_lane`, which has no stepper.
    rotation_distance: Option<f64>,
    name: String,
    /// The unit-local number (`unit: Turtle_1:2` is 2; a lane without it has 0, `AFC_lane.py` L150-154).
    index: u32,
    /// The `T<n>` commands of the lane (`AFCLane.map`, a list since `AFC_lane.py` L168-173); empty until PREP assigns
    /// one (`AFC_functions.py` `TcmdAssign` L393-440). The fake does not enable multiple mapping (`AFC.py` L325), so
    /// the list holds one entry at most and `current_map` (`AFC_lane.py` L175) is always its first.
    map: Vec<String>,
    hub: &'static str,
    /// Position of the `AFC_extruder` in `Afc::heads`.
    head: usize,
    /// Prep and load sensors; one filament in the lane triggers both.
    loaded: bool,
    tool_loaded: bool,
    loaded_to_hub: bool,
    /// The filament reaches past the hub switch without being in the toolhead (a load that stopped on the way; only
    /// `FAKE_AFC_ERROR` leaves it), until `AFC_LANE_RESET` pulls it back.
    past_hub: bool,
    material: String,
    spool_id: Option<u32>,
    color: String,
    multi_color: Vec<String>,
    filament_name: String,
    /// `spool_vendor`, `color_mode` and `filament_id` (`AFC_lane.py` L135-138: empty strings by default).
    spool_vendor: String,
    color_mode: String,
    filament_id: String,
    weight: f64,
    initial_weight: f64,
    extruder_temp: Option<i64>,
    bed_temp: Option<i64>,
    status: &'static str,
    dist_hub: f64,
}

impl Lane {
    fn new(name: String, index: u32, hub: &'static str, head: usize, dist_hub: f64) -> Self {
        let mut lane = Self {
            rotation_distance: None,
            name,
            index,
            map: Vec::new(),
            hub,
            head,
            loaded: false,
            tool_loaded: false,
            loaded_to_hub: false,
            past_hub: false,
            material: String::new(),
            spool_id: None,
            color: String::new(),
            multi_color: Vec::new(),
            filament_name: String::new(),
            spool_vendor: String::new(),
            color_mode: String::new(),
            filament_id: String::new(),
            weight: 0.0,
            initial_weight: 1000.0,
            extruder_temp: None,
            bed_temp: None,
            status: LANE_NONE,
            dist_hub,
        };
        lane.clear_spool();
        lane
    }

    /// `AFC_spool.py` L1642-1667 (`clear_values`).
    fn clear_spool(&mut self) {
        self.spool_id = None;
        self.material = String::new();
        self.color = String::new();
        self.multi_color = Vec::new();
        self.color_mode = String::new();
        self.spool_vendor = String::new();
        self.filament_id = String::new();
        self.weight = 0.0;
        self.extruder_temp = None;
        self.bed_temp = None;
        self.filament_name = String::new();
    }

    /// `AFC_spool.py` L1732-1835 (`_apply_spool_data`): what Spoolman knows of the spool. The vendor is the
    /// name of the filament's vendor (L1785-1788); the slicer filament id comes from the filament's extra field
    /// `orca_filament_id` (L1792-1795), which the fake's Spoolman does not have, so it stays empty.
    fn take_spool(&mut self, id: u32, spool: &Value) {
        let filament = &spool["filament"];
        self.spool_id = Some(id);
        self.material = filament["material"].as_str().unwrap_or_default().to_owned();
        self.extruder_temp = filament["settings_extruder_temp"].as_i64();
        self.bed_temp = filament["settings_bed_temp"].as_i64();
        self.weight = spool["remaining_weight"].as_f64().unwrap_or_default();
        self.initial_weight = spool["initial_weight"].as_f64().unwrap_or(1000.0);
        self.filament_name = filament["name"].as_str().unwrap_or_default().to_owned();
        self.spool_vendor = filament["vendor"]["name"].as_str().unwrap_or_default().to_owned();
        self.filament_id = String::new();
        // The first colour of a multi-colour filament is the lane's colour; its direction `coaxial` is the colour mode
        // `coaxial`, any other `gradient` (L1816-1829).
        match filament["multi_color_hexes"].as_str() {
            Some(hexes) => {
                self.multi_color = hexes.split(',').map(str::to_owned).collect();
                self.color = format!("#{}", self.multi_color[0]);
                let coaxial = filament["multi_color_direction"].as_str() == Some("coaxial");
                self.color_mode = if coaxial { "coaxial" } else { "gradient" }.to_owned();
            }
            None => {
                self.multi_color = Vec::new();
                self.color = format!("#{}", filament["color_hex"].as_str().unwrap_or_default());
                self.color_mode = String::new();
            }
        }
    }

    /// Filament without Spoolman data in it, as after PREP without Spoolman (`AFC_spool._set_values`).
    fn with_unknown_filament(mut self) -> Self {
        self.loaded = true;
        self.status = LANE_LOADED;
        self.weight = DEFAULT_LANE_WEIGHT;
        self.material = DEFAULT_MATERIAL_TYPE.to_owned();
        self
    }

    /// A lane with filament at the start: the spool of Spoolman if there is Spoolman, else a filament of unknown kind.
    fn with_start_filament(self, spoolman: bool, id: u32) -> Self {
        if spoolman { self.with_spool(id) } else { self.with_unknown_filament() }
    }

    /// Filament with a Spoolman spool in it, as after PREP and a Spoolman lookup.
    fn with_spool(mut self, id: u32) -> Self {
        self.loaded = true;
        self.status = LANE_LOADED;
        if let Some(spool) = spoolman::initial_spool(id) {
            self.take_spool(id, &spool);
        }
        self
    }
}

/// An `AFC_extruder` section: the toolhead sensors and the lane in it.
#[derive(Debug, Clone)]
struct Head {
    name: String,
    /// `extruder_name` of the section; the Klipper extruder of the head (defaults to the section's own name).
    extruder_name: String,
    tool_stn: f64,
    tool_stn_unload: f64,
    /// `pin_tool_start`; `buffer` is a valid value that needs no switch (`AFC_extruder.py` L288-298).
    tool_start: Option<&'static str>,
    /// `pin_tool_end` (`AFC_extruder.py` L227).
    tool_end: Option<&'static str>,
    /// `buffer` (`AFC_extruder.py` L233): needed when `pin_tool_start` is `buffer` (`AFC_lane.py` L636-646).
    buffer: Option<&'static str>,
    lane_loaded: Option<String>,
}

impl Head {
    /// A switch reports the filament in the toolhead; the `buffer` start needs none and stays false.
    fn tool_start_status(&self) -> bool {
        self.lane_loaded.is_some() && self.tool_start.is_some_and(|pin| pin != "buffer")
    }

    /// The sensor after the extruder gears sees the filament of the lane in the toolhead.
    fn tool_end_status(&self) -> bool {
        self.lane_loaded.is_some() && self.tool_end.is_some()
    }
}

#[derive(Debug, Clone)]
pub struct Afc {
    layout: AfcLayout,
    lanes: Vec<Lane>,
    heads: Vec<Head>,
    /// The `T<n>` commands in the order AFC registered them (`AFC.tool_cmds`, reported as `maps`); empty until PREP.
    /// `SET_MAP` swaps the lanes behind them, `AFC_RESET_MAPPING` renumbers them.
    maps: Vec<String>,
    /// Simulated seconds until Klipper runs `[delayed_gcode afc_welcome]` (`initial_duration: 2`, `config/AFC.cfg`
    /// L122-128), which runs `PREP`; `None` once it ran or after a manual `PREP`.
    prep_in: Option<f64>,
    /// `afcPrep.assignTcmd` (`AFC_prep.py` L32): true until the first PREP assigned the `T<n>` commands (L303).
    assign_tool_cmds: bool,
    /// Index of the head on the shuttle of a tool changer; the single head of a Box Turtle is always there.
    shuttle: Option<usize>,
    /// The `AFC_buffer` of the unit (`buffer` of `AFC_BoxTurtle`, `AFC_unit.py` L78); the lanes use it.
    buffer: Option<&'static str>,
    /// `AFC.error_state`; `current_state` is `Error` while it is set and `Idle` otherwise (`set_error_state`,
    /// `AFC_error.py` L154-160).
    error: bool,
    /// `AFC.quiet_mode`, off at the start; `AFC_QUIET_MODE ENABLE=` switches it (`AFC.py` L937-958).
    quiet_mode: bool,
    /// `sensor_enabled` of the virtual bypass switch, which AFC creates without a hardware `bypass` sensor (`AFC.py`
    /// L447-452); `SET_FILAMENT_SENSOR SENSOR=virtual_bypass ENABLE=` switches it, and `bypass_state` follows.
    virtual_bypass: bool,
    /// Moonraker has the `spoolman` component, so AFC knows its server (`AFC.spoolman`, `AFC_utils.py` L444-454);
    /// without it `SET_SPOOL_ID` does nothing and AFC never sets the active spool.
    spoolman: bool,
    /// The active spools AFC reported to Moonraker since the session last asked: the spool of the lane after a load
    /// into the toolhead, none after an unload (`AFC_lane.py` L1527, L1546).
    active_spool_events: Vec<Option<u32>>,
    /// Console lines of the last commands (AFC's log errors), which the session sends.
    console: Vec<String>,
    /// `afc_bowden_length` and `afc_unload_bowden_length` of the hub.
    bowden_length: f64,
    unload_bowden_length: f64,
    /// The next `CALIBRATE_AFC` fails (`FAKE_AFC_CALIBRATION_FAIL`).
    calibration_fails: bool,
    deferred: crate::deferred::Deferred,
}

impl Afc {
    pub fn new(layout: AfcLayout, spoolman: bool) -> Self {
        let mut afc = match layout {
            AfcLayout::BoxTurtle => Self::box_turtle(spoolman),
            AfcLayout::Toolchanger => Self::toolchanger(spoolman),
        };
        // The lane in the toolhead at the start is no event: Moonraker keeps its active spool across restarts.
        afc.active_spool_events.clear();
        afc
    }

    /// `AFC_BoxTurtle Turtle_1` with `AFC_stepper lane1` to `lane4`, one `AFC_hub Turtle_1` and `AFC_extruder
    /// extruder`; lane 2 is loaded in the toolhead.
    fn box_turtle(spoolman: bool) -> Self {
        let lane = |number: usize| {
            Lane::new(format!("lane{number}"), number as u32, BOX_TURTLE_UNIT, 0, BOX_TURTLE_DIST_HUB[number - 1])
        };
        let mut lanes = vec![
            lane(1).with_start_filament(spoolman, SPOOL_ON_FIRST_LANE),
            lane(2).with_start_filament(spoolman, SPOOL_ON_SECOND_LANE),
            lane(3).with_start_filament(spoolman, SPOOL_ON_THIRD_LANE),
            lane(4),
        ];
        for (lane, rotation_distance) in lanes.iter_mut().zip(BOX_TURTLE_ROTATION_DISTANCE) {
            lane.rotation_distance = Some(rotation_distance);
        }
        lanes[1].tool_loaded = true;
        lanes[1].loaded_to_hub = true;
        lanes[1].status = LANE_TOOLED;
        let head = Head {
            name: "extruder".to_owned(),
            extruder_name: "extruder".to_owned(),
            // The defaults of `AFC_extruder.py` L236-241, which the template leaves alone.
            tool_stn: 72.0,
            tool_stn_unload: 100.0,
            tool_start: Some("buffer"),
            tool_end: Some(TOOL_END_PIN),
            buffer: Some(BUFFER_NAME),
            lane_loaded: Some("lane2".to_owned()),
        };
        let mut afc = Self::assemble(AfcLayout::BoxTurtle, lanes, vec![head], Some(0), spoolman);
        afc.buffer = Some(BUFFER_NAME);
        afc
    }

    /// `AFC_Toolchanger Tools` with `AFC_extruder e0` to `e3`, each with its own `AFC_lane` (the template
    /// `AFC_Hardware_U1.cfg`); the head `e1` is on the shuttle with its lane in the toolhead.
    fn toolchanger(spoolman: bool) -> Self {
        let head = |number: usize| Head {
            name: format!("e{number}"),
            extruder_name: if number == 0 { "extruder".to_owned() } else { format!("extruder{number}") },
            tool_stn: 50.0,
            tool_stn_unload: 60.0,
            tool_start: None,
            tool_end: None,
            buffer: None,
            lane_loaded: None,
        };
        let lane = |number: usize| Lane::new(format!("e{number}"), 0, DIRECT_HUB, number, DEFAULT_DIST_HUB);
        let lanes = vec![
            lane(0).with_start_filament(spoolman, SPOOL_ON_FIRST_LANE),
            lane(1).with_start_filament(spoolman, SPOOL_ON_SECOND_LANE),
            lane(2).with_start_filament(spoolman, SPOOL_ON_THIRD_LANE),
            lane(3),
        ];
        let mut afc = Self::assemble(AfcLayout::Toolchanger, lanes, (0..4).map(head).collect(), Some(1), spoolman);
        afc.load_into_tool(1);
        afc
    }

    fn assemble(layout: AfcLayout, lanes: Vec<Lane>, heads: Vec<Head>, shuttle: Option<usize>, spoolman: bool) -> Self {
        Self {
            layout,
            lanes,
            heads,
            maps: Vec::new(),
            prep_in: Some(PREP_DELAY),
            assign_tool_cmds: true,
            shuttle,
            buffer: None,
            error: false,
            quiet_mode: false,
            virtual_bypass: false,
            spoolman,
            active_spool_events: Vec::new(),
            console: Vec::new(),
            bowden_length: HUB_BOWDEN_LENGTH,
            unload_bowden_length: HUB_BOWDEN_LENGTH,
            calibration_fails: false,
            deferred: Default::default(),
        }
    }

    /// The Klipper extruder of the head on the shuttle of a tool changer; `None` for the Box Turtle.
    pub fn shuttle_extruder(&self) -> Option<&str> {
        match self.layout {
            AfcLayout::BoxTurtle => None,
            AfcLayout::Toolchanger => self.shuttle.map(|head| self.heads[head].extruder_name.as_str()),
        }
    }

    /// The `AFC_extruder` sections (heads of a tool changer).
    pub fn head_count(&self) -> usize {
        self.heads.len()
    }

    pub fn is_toolchanger(&self) -> bool {
        self.layout == AfcLayout::Toolchanger
    }

    /// Lets simulated time pass: after `PREP_DELAY` the delayed G-code `afc_welcome` runs PREP.
    pub fn advance(&mut self, seconds: f64) {
        let Some(left) = self.prep_in else { return };
        if left > seconds {
            self.prep_in = Some(left - seconds);
        } else {
            self.prep();
        }
    }

    /// `PREP` (`AFC_prep.py` L98-310), as far as the fake models it: on the first run every lane without a `T<n>`
    /// gets the lowest free one, in unit order and then lane order (`system_Test` L256 calls `TcmdAssign`, which
    /// L404-420 of `AFC_functions.py` implements), and the command is registered (L432-438). Later runs keep the
    /// commands (`assignTcmd` is false from L303 on). The rest of PREP (moving the lanes, restoring the saved state)
    /// is not simulated; PREP takes no simulated time here.
    pub fn prep(&mut self) {
        self.prep_in = None;
        if !std::mem::take(&mut self.assign_tool_cmds) {
            return;
        }
        for lane in &mut self.lanes {
            if lane.map.is_empty()
                && let Some(cmd) = (0..99).map(|number| format!("T{number}")).find(|cmd| !self.maps.contains(cmd))
            {
                lane.map = vec![cmd];
            }
            for cmd in &lane.map {
                if !self.maps.contains(cmd) {
                    self.maps.push(cmd.clone());
                }
            }
        }
    }

    /// `AFC.current`: the lane in the toolhead that is on the shuttle (`AFC_functions.py` L437-447, L472-483).
    fn current(&self) -> Option<usize> {
        let head = self.shuttle?;
        let name = self.heads[head].lane_loaded.as_deref()?;
        self.lane_index(name)
    }

    /// `SET_FILAMENT_SENSOR SENSOR=virtual_bypass ENABLE=`. The command itself succeeds; enabled while a lane is loaded,
    /// AFC switches it back off at its next status and logs an error (`get_bypass_state`, `AFC.py` L863-866).
    pub fn set_virtual_bypass(&mut self, enabled: bool) {
        match self.current().filter(|_| enabled) {
            Some(lane) => {
                self.virtual_bypass = false;
                self.console.push(format!(
                    "{ERROR_PREFIX}Cannot set virtual bypass, {} is currently loaded.",
                    self.lanes[lane].name
                ));
            }
            None => self.virtual_bypass = enabled,
        }
    }

    /// The console lines of the last commands, oldest first.
    pub fn take_console(&mut self) -> Vec<String> {
        std::mem::take(&mut self.console)
    }

    /// The active spool changes AFC reported since the last call, oldest first.
    pub fn take_active_spool_events(&mut self) -> Vec<Option<u32>> {
        std::mem::take(&mut self.active_spool_events)
    }

    /// AFC takes weight off the lane in the toolhead for the filament that passed (`update_remaining_weight`, never
    /// below 0). `length` is in mm.
    pub fn consume_filament(&mut self, length: f64) {
        let Some(lane) = self.current() else { return };
        let volume = std::f64::consts::PI * (FILAMENT_DIAMETER / 2.0).powi(2) * length;
        let lane = &mut self.lanes[lane];
        lane.weight = (lane.weight - volume * FILAMENT_DENSITY / 1000.0).max(0.0);
    }

    /// The lanes with a stepper (`AFC_stepper <name>`) and the `rotation_distance` of each in the config.
    pub fn extruder_steppers(&self) -> impl Iterator<Item = (&str, f64)> {
        self.lanes.iter().filter_map(|lane| lane.rotation_distance.map(|value| (lane.name.as_str(), value)))
    }

    /// `AFC.cmd_LANE_MOVE` (`AFC.py` L1158-1207 at 790e74d), a mux command over the lanes (L426). Its refusals are
    /// error lines (`AFC_error(pause=False)`, `AFC_error.py` L223-241; `AFC_logger.py` L238) and the command ends
    /// well. The move blocks until it is over (`AFC_stepper.py` `_move`) at the speeds of `AFC.py` L265-268 (their
    /// defaults), a long move from 200 mm on (`AFC.py` L1198-1199, quiet mode `AFC_lane.py` L966-967); the
    /// acceleration is left out. Nothing of it shows in AFC's status (its message queue is not simulated).
    fn lane_move(
        &mut self,
        line: &str,
        lane: Option<&str>,
        distance: Option<&str>,
        force: Option<&str>,
        printing: bool,
    ) -> Result<(), CommandError> {
        let lane = lane.ok_or_else(|| CommandError::new(format!("Error on '{line}': missing LANE")))?;
        let lane = self.mux_lane(Some(lane))?;
        let force = force
            .map(|text| {
                text.parse::<i64>().map_err(|_| CommandError::new(format!("Error on '{line}': unable to parse {text}")))
            })
            .transpose()?;
        if printing && force != Some(1) {
            self.console.push(format!("{ERROR_PREFIX}Cannot move lane while printer is printing"));
            return Ok(());
        }
        let distance = distance.map(|text| float_param(line, "DISTANCE", text, Bound::None)).transpose()?;
        let distance = distance.unwrap_or(0.0);
        if distance == 0.0 {
            self.console.push(format!("{ERROR_PREFIX}Distance to move cannot be zero"));
            return Ok(());
        }
        // An `AFC_lane` has no drive stepper, so its `move` does nothing (`AFC_lane.py` L1020).
        if self.lanes[lane].rotation_distance.is_some() {
            let speed = match distance.abs() {
                _ if self.quiet_mode => QUIET_MOVES_SPEED,
                length if length >= LONG_MOVE_FROM => LONG_MOVES_SPEED,
                _ => SHORT_MOVES_SPEED,
            };
            self.deferred.add(distance.abs() / speed, []);
        }
        Ok(())
    }

    fn lane_index(&self, name: &str) -> Option<usize> {
        self.lanes.iter().position(|lane| lane.name == name)
    }

    /// A lane as `register_mux_command(..., "LANE", name, ...)` finds it: only the exact name.
    fn mux_lane(&self, lane: Option<&str>) -> Result<usize, CommandError> {
        let name = lane.ok_or_else(|| CommandError::new("Missing parameter LANE"))?;
        self.lane_index(name).ok_or_else(|| {
            let names: Vec<String> = self.lanes.iter().map(|lane| lane.name.clone()).collect();
            crate::printer::mux_error(name, "LANE", &names)
        })
    }

    pub fn apply(&mut self, command: AfcCommand, homed: bool, printing: bool) -> Result<(), CommandError> {
        match command {
            AfcCommand::ChangeTool { lane } => self.change_tool_command(lane.as_deref(), homed),
            AfcCommand::ToolLoad { lane } => self.tool_load_command(lane.as_deref(), homed),
            AfcCommand::ToolUnload { lane } => {
                self.tool_unload_command(lane.as_deref());
                Ok(())
            }
            AfcCommand::LaneMove { line, lane, distance, force } => {
                self.lane_move(&line, lane.as_deref(), distance.as_deref(), force.as_deref(), printing)
            }
            AfcCommand::LaneUnload { lane } => self.lane_unload_command(lane.as_deref(), printing),
            AfcCommand::SetSpoolId { lane, spool_id } => self.set_spool_id(lane.as_deref(), spool_id.as_deref()),
            AfcCommand::SetColor { lane, color } => {
                let lane = self.mux_lane(lane.as_deref())?;
                // `AFC_spool.py` L197-212: a missing COLOR is black; the colour keeps one `#`.
                let color = color.unwrap_or_else(|| "#000000".to_owned());
                self.lanes[lane].color = format!("#{}", color.replace('#', ""));
                self.lanes[lane].multi_color = Vec::new();
                Ok(())
            }
            AfcCommand::SetMaterial { lane, material } => {
                let lane = self.mux_lane(lane.as_deref())?;
                let material = material.ok_or_else(|| CommandError::new("Missing parameter MATERIAL"))?;
                self.lanes[lane].material = material;
                Ok(())
            }
            AfcCommand::SetSpoolTemp { lane, extruder_temp } => {
                let lane = self.mux_lane(lane.as_deref())?;
                // `gcmd.get_int('EXTRUDER_TEMP', cur_lane.extruder_temp, minval=0)`: missing keeps the value.
                if let Some(text) = extruder_temp {
                    let temp = text.parse::<i64>().ok().filter(|temp| *temp >= 0).ok_or_else(|| {
                        CommandError::new("Error on 'AFC_SET_SPOOL_TEMP': EXTRUDER_TEMP must be at least 0")
                    })?;
                    self.lanes[lane].extruder_temp = Some(temp);
                }
                Ok(())
            }
            AfcCommand::SetMap { lane, map } => self.set_map(lane.as_deref(), map.as_deref()),
            AfcCommand::ResetMapping { runout } => {
                self.reset_mapping(runout.as_deref());
                Ok(())
            }
            AfcCommand::Prep => {
                self.prep();
                Ok(())
            }
            AfcCommand::ResetFailure => {
                self.error = false;
                Ok(())
            }
            AfcCommand::QuietMode { enabled } => {
                self.quiet_mode = enabled.unwrap_or(self.quiet_mode);
                Ok(())
            }
            AfcCommand::Calibrate(request) => self.calibrate(&request),
            AfcCommand::HappyPrinting { step } => {
                self.happy_printing(step.as_deref());
                Ok(())
            }
            AfcCommand::CalibrationMenu => Ok(()),
            AfcCommand::FakeCalibrationFail => {
                self.fake_calibration_fail();
                Ok(())
            }
            AfcCommand::LaneReset { lane } => {
                self.lane_reset(lane.as_deref());
                Ok(())
            }
            AfcCommand::UnselectTool => {
                self.unselect_tool();
                Ok(())
            }
            AfcCommand::FakeError { lane } => self.fake_error(lane.as_deref()),
            AfcCommand::FakeInsert { lane } => self.fake_insert(lane.as_deref(), printing),
        }
    }

    /// `AFC_spool.cmd_AFC_RESET_MAPPING` (L1893-1915) and `_reset_mapping` (L1917-1976) without lanes mapped in the
    /// configuration (the fake has none): the lanes get `T0`, `T1`, ... in unit order and then lane order, one command
    /// each (L1934-1952). A command no lane had before is registered (L1947-1948, appended to `maps`), one no lane has
    /// now is dropped (L1954-1963). `RUNOUT` defaults to `yes` (L1914); the fake has no runout lanes, so it only
    /// changes the log line (L1976).
    fn reset_mapping(&mut self, runout: Option<&str>) {
        for (number, lane) in self.lanes.iter_mut().enumerate() {
            lane.map = vec![format!("T{number}")];
        }
        let now: Vec<String> = self.lanes.iter().flat_map(|lane| lane.map.clone()).collect();
        self.maps.retain(|cmd| now.contains(cmd));
        for cmd in now {
            if !self.maps.contains(&cmd) {
                self.maps.push(cmd);
            }
        }
        let runout_too = !runout.unwrap_or("yes").eq_ignore_ascii_case("no");
        self.console.push(format!("Tool mappings reset{}", if runout_too { " and runout lanes reset" } else { "" }));
    }

    /// `AFC_functions.cmd_AFC_LANE_RESET` (L3323-3438 at 790e74d) with AFC's messages. It closes the dialog first; a
    /// refusal is an error line (`AFC_error(pause=False)`, `AFC_error.py` L223-241) and the command ends well.
    fn lane_reset(&mut self, lane: Option<&str>) {
        self.console.push("// action:prompt_end".to_owned());
        if let Err(message) = self.pull_lane_back(lane) {
            self.console.push(format!("!! {message}"));
        }
    }

    /// Pulling back a lane whose filament is not the one in the hub never clears the hub, so AFC gives up after the
    /// bowden length.
    fn pull_lane_back(&mut self, lane: Option<&str>) -> Result<(), String> {
        let name = lane.ok_or("No lane selected to reset, please provide a lane to reset.")?;
        let index = self.lane_index(name).ok_or_else(|| format!("'{name}' is not a valid lane"))?;
        // A lane without hub has a stand-in hub that is always clear (`AFC_lane.py` L611-615).
        if self.lanes[index].hub == DIRECT_HUB || !self.hub_state() {
            return Err(format!("Hub is already clear while trying to reset '{name}'"));
        }
        if let Some(loaded) = self.current() {
            let loaded = &self.lanes[loaded].name;
            return Err(format!("Toolhead is loaded with '{loaded}', unload or check sensor before resetting lane"));
        }
        self.console.push(format!("// Resetting {name} to hub"));
        if !self.lanes[index].loaded {
            return Err(format!("'{name}' failed to reset to hub, load switch became false during reset"));
        }
        self.lanes[index].past_hub = false;
        if self.hub_state() {
            return Err(format!("'{name}' failed to reset to hub"));
        }
        self.lanes[index].loaded_to_hub = true;
        self.console.push(format!("// {name} reset to hub, take necessary action"));
        Ok(())
    }

    /// `AFC_Toolchanger.cmd_AFC_UNSELECT_TOOL` (L153-190): the head on the shuttle goes to its dock and keeps its
    /// filament. Without AFC's tool changer the command does not exist and the fake ignores it. AFC leaves
    /// `current_state` at `ToolDock`; the fake keeps `Idle`.
    fn unselect_tool(&mut self) {
        if self.is_toolchanger() {
            self.shuttle = None;
        }
    }

    /// The test hook `FAKE_AFC_ERROR [LANE=]`: the error state of AFC; with a lane as after a load that stopped past the
    /// hub, the toolhead empty.
    fn fake_error(&mut self, lane: Option<&str>) -> Result<(), CommandError> {
        if let Some(name) = lane {
            let index = self.mux_lane(Some(name))?;
            if self.lanes[index].hub == DIRECT_HUB || !self.lanes[index].loaded {
                return Err(CommandError::new(format!("FAKE_AFC_ERROR: '{name}' has no filament or no hub")));
            }
            if let Some(current) = self.current() {
                self.unload_from_tool(current);
            }
            self.lanes[index].past_hub = true;
            self.lanes[index].loaded_to_hub = true;
        }
        self.error = true;
        Ok(())
    }

    /// The test hook `FAKE_AFC_INSERT LANE=` (not in AFC): a user pushes filament into the empty lane, which sets the
    /// prep sensor, so `AFCLane.prep_callback` (`AFC_lane.py` L1379-1498, AFC 9d18ca2) runs. The fake does it in one
    /// step, as it simulates no AFC move over time.
    /// - Printing: AFC's error `Cannot load <lane> spool while printer is actively moving or homing` (L1438-1442,
    ///   `AFC_error(..., False)`, no pause); the lane stays as it was. The fake only knows `printing`, not moving
    ///   or homing, and no other lane with `prep_active`.
    /// - Lane not empty (prep already set): the callback would not load (L1426-1428 needs the load sensor false;
    ///   with both set L1488-1496 reports an error). The fake only answers a fake-only error text.
    /// - Otherwise `prep_load` moves until the load sensor triggers (`AFC_BoxTurtle.py` L636-666), `status` is
    ///   `None` (L1451), `prep_post_load` sets `loaded_to_hub` if the lane's hub is no direct hub and `load_to_hub`
    ///   is on (`AFC_BoxTurtle.py` L668-687; global default true, `AFC.py` L305), then `set_loaded` (L1790-1798)
    ///   sets status `Loaded` and `_set_values` (`AFC_spool.py` L1612-1640) gives a lane without spool and colour
    ///   the default material and 1000 g (the fake has no `remember_spool` and no `next_spool_id`). `prep` and `load`
    ///   are true, `get_filament_status` (`AFC_functions.py` L711-718) reports `Ready`.
    /// - Assumption: a lane on the direct hub of a tool changer (`afc-toolchanger`) gets the same plain state change
    ///   with `loaded_to_hub` false; AFC's `direct_load` hub would run `TOOL_LOAD` itself (L1456-1471), but the
    ///   behaviour of the U1 unit's `prep_load` is not traced.
    fn fake_insert(&mut self, lane: Option<&str>, printing: bool) -> Result<(), CommandError> {
        let index = self.mux_lane(lane)?;
        let lane = &mut self.lanes[index];
        if lane.loaded {
            return Err(CommandError::new(format!("FAKE_AFC_INSERT: '{}' already has filament", lane.name)));
        }
        if printing {
            return Err(CommandError::new(format!(
                "Cannot load {} spool while printer is actively moving or homing",
                lane.name
            )));
        }
        lane.loaded = true;
        lane.loaded_to_hub = lane.hub != DIRECT_HUB;
        lane.status = LANE_LOADED;
        if lane.spool_id.is_none() && lane.color.is_empty() {
            lane.material = DEFAULT_MATERIAL_TYPE.to_owned();
            lane.weight = DEFAULT_LANE_WEIGHT;
        }
        Ok(())
    }

    /// `T<n>`: the lane behind the command (`AFC.cmd_CHANGE_TOOL` L2722-2745: `tool_cmds`). Before PREP the command is
    /// not registered and Klipper does not know it.
    pub fn change_tool_by_map(&mut self, tool: usize, homed: bool) -> Result<(), CommandError> {
        let map = format!("T{tool}");
        match self.lanes.iter().position(|lane| lane.map.contains(&map)) {
            Some(lane) => self.change_tool(lane, homed),
            None => Err(CommandError::new(format!("Unknown command:\"{map}\""))),
        }
    }

    fn change_tool_command(&mut self, lane: Option<&str>, homed: bool) -> Result<(), CommandError> {
        // `CHANGE_TOOL LANE=` looks the lane up case-insensitively among the lanes behind a `T<n>` (L2354-2360).
        let found = lane.and_then(|name| self.lanes.iter().position(|lane| lane.name.eq_ignore_ascii_case(name)));
        match found {
            Some(lane) => self.change_tool(lane, homed),
            None => Err(CommandError::new("I did not understand the change -- CHANGE_TOOL")),
        }
    }

    /// `AFC.CHANGE_TOOL` (L2381-2480): unloads the lane in the toolhead, then loads the new one. A lane that is not
    /// loaded fails before anything moves here; AFC unloads first.
    fn change_tool(&mut self, lane: usize, homed: bool) -> Result<(), CommandError> {
        require_homed(homed)?;
        if self.current() == Some(lane) {
            return Ok(());
        }
        self.require_filament(lane)?;
        if let Some(current) = self.current() {
            self.unload_from_tool(current);
        }
        self.load_into_tool(lane);
        Ok(())
    }

    fn tool_load_command(&mut self, lane: Option<&str>, homed: bool) -> Result<(), CommandError> {
        let lane = self.mux_lane(lane)?;
        if self.lanes[lane].tool_loaded {
            return Err(CommandError::new(format!("Not loading {}, already loaded", self.lanes[lane].name)));
        }
        require_homed(homed)?;
        self.require_filament(lane)?;
        // `TOOL_LOAD` unloads what the head of the lane holds first (L1490-1505).
        let head = self.lanes[lane].head;
        if let Some(loaded) = self.heads[head].lane_loaded.clone().and_then(|name| self.lane_index(&name)) {
            self.unload_from_tool(loaded);
        }
        self.load_into_tool(lane);
        Ok(())
    }

    /// `TOOL_UNLOAD [LANE=]` (L1828-1860): the lane in the toolhead without a name; an unknown lane is only logged.
    fn tool_unload_command(&mut self, lane: Option<&str>) {
        let lane = match lane {
            Some(name) => self.lane_index(name),
            None => self.current(),
        };
        if let Some(lane) = lane.filter(|lane| self.lanes[*lane].tool_loaded) {
            self.unload_from_tool(lane);
        }
    }

    /// `LANE_UNLOAD LANE=` (L1321-1380): ejects a lane that is not in the toolhead; the filament is taken out by hand.
    fn lane_unload_command(&mut self, lane: Option<&str>, printing: bool) -> Result<(), CommandError> {
        if printing {
            return Err(CommandError::new("Cannot eject lane while printer is printing"));
        }
        let index = self.mux_lane(lane)?;
        let lane = &mut self.lanes[index];
        if lane.tool_loaded {
            return Ok(());
        }
        lane.loaded = false;
        lane.loaded_to_hub = false;
        lane.status = LANE_NONE;
        lane.clear_spool();
        Ok(())
    }

    fn require_filament(&self, lane: usize) -> Result<(), CommandError> {
        if self.lanes[lane].loaded {
            Ok(())
        } else {
            Err(CommandError::new(
                "Current lane not loaded, LOAD TRIGGER NOT TRIGGERED\n||==>--||----||-----||\nTRG   LOAD   HUB   TOOL\nPlease load lane before continuing.",
            ))
        }
    }

    /// `AFC_lane.set_tool_unloaded` (L1536-1547) after `TOOL_UNLOAD`: the lane is not in the toolhead and has no
    /// status; the filament sits at the hub.
    fn unload_from_tool(&mut self, lane: usize) {
        if self.spoolman {
            self.active_spool_events.push(None);
        }
        let head = self.lanes[lane].head;
        self.lanes[lane].tool_loaded = false;
        self.lanes[lane].status = LANE_NONE;
        self.heads[head].lane_loaded = None;
    }

    /// `AFC_lane.set_tool_loaded` (L1510-1530): the lane is in the toolhead of its head, which a tool changer puts on
    /// the shuttle first (`TOOL_LOAD`, `cur_lane.tool_swap()`).
    fn load_into_tool(&mut self, lane: usize) {
        if self.spoolman {
            self.active_spool_events.push(self.lanes[lane].spool_id);
        }
        let head = self.lanes[lane].head;
        if self.is_toolchanger() {
            self.shuttle = Some(head);
        }
        self.lanes[lane].tool_loaded = true;
        self.lanes[lane].loaded_to_hub = true;
        self.lanes[lane].status = LANE_TOOLED;
        self.heads[head].lane_loaded = Some(self.lanes[lane].name.clone());
    }

    /// `AFC_spool.cmd_SET_SPOOL_ID` (L325-370) with Spoolman: only the plain refusals are simulated; AFC logs them.
    /// Without Spoolman (`afc.spoolman is None`) the command does nothing. The same id on the same lane is fetched
    /// again and overwrites weight, material, colour and temperature; an id of another lane is refused with the log
    /// error `SpoolId <id> already assigned to a lane, cannot assign to <lane>.`; a lane in the toolhead then makes
    /// its spool the active one.
    fn set_spool_id(&mut self, lane: Option<&str>, spool_id: Option<&str>) -> Result<(), CommandError> {
        let lane = self.mux_lane(lane)?;
        if !self.spoolman {
            return Ok(());
        }
        let text = spool_id.unwrap_or_default();
        if text.is_empty() {
            // An empty id takes the spool out of the lane (`set_spoolID`: `clear_values`).
            self.lanes[lane].clear_spool();
            return Ok(());
        }
        let Ok(id) = text.parse::<u32>() else { return Ok(()) };
        let taken = self.lanes.iter().any(|other| other.spool_id == Some(id));
        if taken && self.lanes[lane].spool_id != Some(id) {
            self.console.push(format!(
                "{ERROR_PREFIX}SpoolId {id} already assigned to a lane, cannot assign to {}.",
                self.lanes[lane].name
            ));
            return Ok(());
        }
        let Some(spool) = spoolman::initial_spool(id) else { return Ok(()) };
        self.lanes[lane].take_spool(id, &spool);
        if self.current() == Some(lane) {
            self.active_spool_events.push(Some(id));
        }
        Ok(())
    }

    /// `AFC_spool.cmd_SET_MAP` (L1036-1075) and `_set_map` (L1077-1128) without multiple mapping (L1103-1113): the lane
    /// takes the command and the lane that had it takes the lane's old list. It registers no command, so `maps` stays
    /// as it is. A command that is not in `maps` is a log error (L1055), a command the lane has already an
    /// info line (L1070-1072). A missing `MAP` makes `gcmd.get` fail in Klipper; the fake keeps ignoring it.
    fn set_map(&mut self, lane: Option<&str>, map: Option<&str>) -> Result<(), CommandError> {
        let lane = self.mux_lane(lane)?;
        let Some(map) = map.map(str::to_ascii_uppercase) else { return Ok(()) };
        if !self.maps.contains(&map) {
            self.console.push(format!("{ERROR_PREFIX}Invalid map command: {map}"));
            return Ok(());
        }
        let Some(other) = self.lanes.iter().position(|other| other.map.contains(&map)) else { return Ok(()) };
        if other == lane {
            self.console.push(format!("{map} is already mapped to {}", self.lanes[lane].name));
            return Ok(());
        }
        self.lanes[other].map = std::mem::replace(&mut self.lanes[lane].map, vec![map]);
        Ok(())
    }

    /// All objects of AFC.
    pub fn status(&self) -> Map<String, Value> {
        let mut objects = Map::new();
        objects.insert("AFC".to_owned(), self.afc_json());
        for (index, lane) in self.lanes.iter().enumerate() {
            let object = match self.layout {
                AfcLayout::BoxTurtle => format!("AFC_stepper {}", lane.name),
                AfcLayout::Toolchanger => format!("AFC_lane {}", lane.name),
            };
            objects.insert(object, self.lane_json(index));
        }
        for head in 0..self.heads.len() {
            objects.insert(format!("AFC_extruder {}", self.heads[head].name), self.head_json(head));
        }
        if let Some(buffer) = self.buffer {
            objects.insert(format!("AFC_buffer {buffer}"), self.buffer_json());
        }
        for (name, detected) in self.switch_sensors() {
            objects
                .insert(format!("{SWITCH_SENSOR} {name}"), json!({ "enabled": true, "filament_detected": detected }));
        }
        // With `show_quiet_mode: True` (default, `AFC.py` L230) AFC creates a virtual `filament_switch_sensor
        // quiet_mode` (L455-458, `AFC_utils.py` L42-90) that mirrors quiet mode (L821-847). It has no section of its
        // own in the configuration.
        objects.insert(
            format!("{SWITCH_SENSOR} quiet_mode"),
            json!({ "enabled": self.quiet_mode, "filament_detected": self.quiet_mode }),
        );
        // Without a hardware `bypass` sensor AFC creates the virtual `filament_switch_sensor virtual_bypass` (L447-452,
        // `AFC_utils.py` L42-90), likewise without a section of its own; `get_bypass_state` mirrors the switch into
        // `filament_present` (L849-880).
        objects.insert(
            format!("{SWITCH_SENSOR} {VIRTUAL_BYPASS}"),
            json!({ "enabled": self.virtual_bypass, "filament_detected": self.virtual_bypass }),
        );
        match self.layout {
            AfcLayout::BoxTurtle => {
                objects.insert(format!("AFC_hub {BOX_TURTLE_UNIT}"), self.hub_json());
                objects.insert(format!("AFC_BoxTurtle {BOX_TURTLE_UNIT}"), self.unit_json());
            }
            AfcLayout::Toolchanger => {
                objects.insert(format!("AFC_Toolchanger {TOOLCHANGER_UNIT}"), self.unit_json());
            }
        }
        objects
    }

    fn unit(&self) -> (&'static str, &'static str) {
        match self.layout {
            AfcLayout::BoxTurtle => (BOX_TURTLE_TYPE, BOX_TURTLE_UNIT),
            AfcLayout::Toolchanger => (TOOLCHANGER_TYPE, TOOLCHANGER_UNIT),
        }
    }

    fn buffer_names(&self) -> Vec<&'static str> {
        self.buffer.into_iter().collect()
    }

    /// A lane of the buffer is in the toolhead: the buffer is enabled then (`AFC_buffer.enable_buffer`, L310-317).
    fn buffer_active_lane(&self) -> Option<&str> {
        self.lanes.iter().find(|lane| lane.tool_loaded).map(|lane| lane.name.as_str())
    }

    /// `AFC_buffer.last_state`. The fake does not keep the last state: `Advancing` while a lane feeds from the buffer,
    /// else the state before any switch moved. A buffer that was used keeps its last state in AFC.
    fn buffer_state(&self) -> &'static str {
        if self.buffer_active_lane().is_some() { BUFFER_STATE_ADVANCING } else { BUFFER_STATE_IDLE }
    }

    /// The switch sensors AFC registers (`AFC_utils.add_filament_switch`) with the AFC state the fake keeps, named
    /// without the object prefix. Only what the config has pins for: the Box Turtle template has `prep` and `load` for
    /// every lane (`templates/AFC_Turtle_1.cfg` L35-36, ...; `AFC_lane.py` L257-282), a hub with a `switch_pin` (L123;
    /// `AFC_hub.py` L69-70), a TurtleNeck buffer (`AFC_buffer.py` L97-108) and the head's tool sensors
    /// (`AFC_extruder.py` L295-322; none for `pin_tool_start: buffer`). The U1 template has none of these pins
    /// (`templates/AFC_Hardware_U1.cfg`: no `prep`, `load`, `switch_pin`, only `u1_filament_sensor_name`).
    fn switch_sensors(&self) -> Vec<(String, bool)> {
        let mut sensors = Vec::new();
        if self.layout == AfcLayout::BoxTurtle {
            for lane in &self.lanes {
                sensors.push((format!("{}_prep", lane.name), lane.loaded));
                sensors.push((format!("{}_load", lane.name), lane.loaded));
            }
            sensors.push((format!("{BOX_TURTLE_UNIT}_Hub"), self.hub_state()));
        }
        if let Some(buffer) = self.buffer {
            // Neither switch is pressed while the buffer sits between them; the fake does not move it.
            sensors.push((format!("{buffer}_expanded"), false));
            sensors.push((format!("{buffer}_compressed"), false));
        }
        for head in &self.heads {
            if head.tool_start.is_some_and(|pin| pin != "buffer") {
                sensors.push((format!("{}_tool_start", head.name), head.tool_start_status()));
            }
            if head.tool_end.is_some() {
                sensors.push((format!("{}_tool_end", head.name), head.tool_end_status()));
            }
        }
        sensors
    }

    /// The switch of the hub sees the filament of a lane in the toolhead or of one stopped past the hub.
    fn hub_state(&self) -> bool {
        self.lanes.iter().any(|lane| lane.tool_loaded || lane.past_hub)
    }

    /// `AFC_buffer.get_status` (`AFC_buffer.py` L664-702) of a buffer of type `switched` with the defaults of the
    /// options (L68-73, L90-92): no fault detection, no fault tracking. The rotation distance of the lane's stepper
    /// is not simulated.
    fn buffer_json(&self) -> Value {
        let active = self.buffer_active_lane();
        json!({
            "state": self.buffer_state(),
            "lanes": self.lane_names(),
            "enabled": active.is_some(),
            "rotation_distance": null,
            "active_lane": active,
            "multiplier_high": 1.1,
            "multiplier_low": 0.9,
            "multiplier": 1,
            "fault_detection_enabled": false,
            "error_sensitivity": 0,
            "fault_timer": null,
            "distance_to_fault": null,
        })
    }

    fn lane_names(&self) -> Vec<&str> {
        self.lanes.iter().map(|lane| lane.name.as_str()).collect()
    }

    /// The hubs that are real `AFC_hub` objects; the lanes of a tool changer have the `direct` hub (`afcUnit.get_status`,
    /// `AFC_unit.py` L264-278: `is_direct_hub`).
    fn hub_names(&self) -> Vec<&'static str> {
        match self.layout {
            AfcLayout::BoxTurtle => vec![BOX_TURTLE_UNIT],
            AfcLayout::Toolchanger => Vec::new(),
        }
    }

    /// `AFC.get_status` (`AFC.py` L2929-2965).
    fn afc_json(&self) -> Value {
        let (unit_type, unit_name) = self.unit();
        json!({
            "version": AFC_VERSION,
            "current_load": self.current().map(|lane| self.lanes[lane].name.as_str()),
            "current_lane": null,
            "next_lane": null,
            "current_state": if self.error { "Error" } else { "Idle" },
            "current_toolchange": 0,
            "number_of_toolchanges": 0,
            "spoolman": self.spoolman.then_some(SPOOLMAN_SERVER),
            "td1_present": self.has_td1(),
            "lane_data_enabled": false,
            "error_state": self.error,
            "bypass_state": self.virtual_bypass,
            "quiet_mode": self.quiet_mode,
            "position_saved": false,
            "units": [format!("{unit_type} {unit_name}")],
            "lanes": self.lane_names(),
            "maps": self.maps,
            "extruders": self.heads.iter().map(|head| head.name.as_str()).collect::<Vec<_>>(),
            "hubs": self.hub_names(),
            "buffers": self.buffer_names(),
            "message": { "message": "", "type": "" },
            "led_state": true,
            // `enable_multiple_mapping` is off by default (`AFC.py` L325) and the fake has no command to enable it.
            "multiple_tool_mapping": false,
        })
    }

    /// `AFCLane.get_status` (`AFC_lane.py` L2626-2686).
    fn lane_json(&self, index: usize) -> Value {
        let lane = &self.lanes[index];
        let in_tool = self.heads[lane.head].lane_loaded.as_deref() == Some(lane.name.as_str());
        let (filament_status, filament_status_led) = match (lane.loaded, in_tool) {
            (true, true) => ("In Tool", STATUS_LED_IN_TOOL),
            (true, false) => ("Ready", STATUS_LED_READY),
            (false, _) => ("Not Ready", STATUS_LED_NOT_READY),
        };
        let mut status = json!({
            "name": lane.name,
            "unit": self.unit().1,
            "hub": lane.hub,
            "extruder": self.heads[lane.head].name,
            "buffer": self.buffer,
            "buffer_status": self.buffer.map(|_| self.buffer_state()),
            "lane": lane.index,
            "map": lane.map,
            "current_map": lane.map.first().map_or("", String::as_str),
            "load": lane.loaded,
            "prep": lane.loaded,
            "tool_loaded": lane.tool_loaded,
            "loaded_to_hub": lane.loaded_to_hub,
            "material": lane.material,
            "remember_spool": false,
            "spool_id": lane.spool_id,
            "color": lane.color,
            "filament_name": lane.filament_name,
            "spool_vendor": lane.spool_vendor,
            "multi_color_hexes": lane.multi_color,
            "color_mode": lane.color_mode,
            "filament_id": lane.filament_id,
            "initial_weight": lane.initial_weight,
            "weight": lane.weight,
            "extruder_temp": lane.extruder_temp,
            "bed_temp": lane.bed_temp,
            "runout_lane": null,
            "filament_status": filament_status,
            "filament_status_led": filament_status_led,
            "status": lane.status,
            "dist_hub": lane.dist_hub,
            "td1_td": "",
            "td1_color": "",
            "td1_scan_time": "",
        });
        // Only the stepper lanes of a Box Turtle have `_endstops` (`AFC_stepper.py` L136-137, L574-656; the status
        // lists its keys, `AFC_lane.py` L2683-2684): `load`, then `hub`, `tool_start` (`pin_tool_start: buffer` takes the
        // buffer's advance pin), `tool_end`, `buffer_advance` and `buffer_trailing`, each only with a pin in the
        // configuration. The prep, load and hub switches of the lane are in `endstops` (no underscore), not here.
        if self.layout == AfcLayout::BoxTurtle {
            status["endstops"] = json!("load,hub,tool_start,tool_end,buffer_advance,buffer_trailing");
        }
        status
    }

    /// `AFCExtruder.get_status` (`AFC_extruder.py` L1286-1306).
    fn head_json(&self, index: usize) -> Value {
        let head = &self.heads[index];
        let lanes: Vec<&str> =
            self.lanes.iter().filter(|lane| lane.head == index).map(|lane| lane.name.as_str()).collect();
        let on_shuttle = match self.layout {
            AfcLayout::BoxTurtle => true,
            AfcLayout::Toolchanger => self.shuttle == Some(index),
        };
        json!({
            "tool_stn": head.tool_stn,
            "tool_stn_unload": head.tool_stn_unload,
            "tool_sensor_after_extruder": 0.0,
            "tool_unload_speed": 25.0,
            "tool_load_speed": 25.0,
            "buffer": head.buffer,
            "lane_loaded": head.lane_loaded,
            "tool_start": head.tool_start,
            "tool_start_status": head.tool_start_status(),
            "tool_end": head.tool_end,
            "tool_end_status": head.tool_end_status(),
            "lanes": lanes,
            "on_shuttle": on_shuttle,
            "is_standalone": false,
            "next_pickup": false,
            "status": "Idle",
            "extruder_name": head.extruder_name,
        })
    }

    /// `afc_hub.get_status` (`AFC_hub.py` L235-253); the switch sees the filament of a lane in the toolhead.
    fn hub_json(&self) -> Value {
        json!({
            "state": self.hub_state(),
            "cut": false,
            "cut_cmd": "AFC",
            "cut_dist": 50.0,
            "cut_clear": 120.0,
            "cut_min_length": 300.0,
            "cut_servo_pass_angle": 10.0,
            "cut_servo_clip_angle": 180.0,
            "cut_servo_prep_angle": 80.0,
            "lanes": self.lane_names(),
            "afc_bowden_length": self.bowden_length,
        })
    }

    /// `afcUnit.get_status` (`AFC_unit.py` L263-277).
    fn unit_json(&self) -> Value {
        json!({
            "lanes": self.lane_names(),
            "extruders": self.heads.iter().map(|head| head.name.as_str()).collect::<Vec<_>>(),
            "hubs": self.hub_names(),
            "buffers": self.buffer_names(),
        })
    }

    /// The settings of the AFC sections. Klipper lowercases section names; `AFC_extruder` records its `extruder_name`
    /// even when the option is missing (`AFC_extruder.py` L222-223: default is the section's own name), and that is
    /// the only place that names the head's Klipper extruder.
    pub fn config_sections(&self) -> Vec<(String, Value)> {
        let mut sections = vec![
            // `AFC.py` L228: without `auto_home` a tool load on an unhomed printer is refused. Klipper lists the default
            // of `default_material_temps` (`AFC.py` L161-162, main 2026-11) as the list `getlists` returns.
            (
                "afc".to_owned(),
                json!({
                    "auto_home": false,
                    "enable_sensors_in_gui": true,
                    "default_material_temps": ["default: 235", "PLA:210", "PETG:235", "ABS:235", "ASA:235"],
                }),
            ),
        ];
        match self.layout {
            AfcLayout::BoxTurtle => self.box_turtle_sections(&mut sections),
            AfcLayout::Toolchanger => self.toolchanger_sections(&mut sections),
        }
        sections
    }

    fn box_turtle_sections(&self, sections: &mut Vec<(String, Value)>) {
        sections.push((
            format!("afc_boxturtle {}", BOX_TURTLE_UNIT.to_lowercase()),
            json!({ "hub": BOX_TURTLE_UNIT, "extruder": "extruder", "buffer": BUFFER_NAME }),
        ));
        for lane in &self.lanes {
            let mut options = json!({
                "unit": format!("{BOX_TURTLE_UNIT}:{}", lane.index),
                // The pin names are assumed, as for `prep` and `load`.
                "step_pin": format!("{BOX_TURTLE_UNIT}:M{}_STEP", lane.index),
                "rotation_distance": lane.rotation_distance,
                "dist_hub": lane.dist_hub,
                "prep": format!("^!{BOX_TURTLE_UNIT}:TRG{}", lane.index),
                "load": format!("^{BOX_TURTLE_UNIT}:EXT{}", lane.index),
            });
            if lane.name == calibration::TD1_LANE {
                options["td1_device_id"] = json!(calibration::TD1_DEVICE_ID);
            }
            sections.push((format!("afc_stepper {}", lane.name), options));
        }
        sections.push((
            format!("afc_hub {}", BOX_TURTLE_UNIT.to_lowercase()),
            // `templates/AFC_Turtle_1.cfg` L123.
            json!({
                "switch_pin": format!("^{BOX_TURTLE_UNIT}:HUB"),
                "afc_bowden_length": self.bowden_length,
                "move_dis": calibration::HUB_MOVE_DIS,
                "cut": false,
            }),
        ));
        if let Some(buffer) = self.buffer {
            sections.push((
                format!("afc_buffer {}", buffer.to_lowercase()),
                json!({
                    "type": "switched",
                    "advance_pin": BUFFER_ADVANCE_PIN,
                    "trailing_pin": BUFFER_TRAILING_PIN,
                }),
            ));
        }
        for head in &self.heads {
            sections.push((format!("afc_extruder {}", head.name), head_settings(head)));
        }
    }

    fn toolchanger_sections(&self, sections: &mut Vec<(String, Value)>) {
        sections.push((format!("afc_toolchanger {}", TOOLCHANGER_UNIT.to_lowercase()), json!({})));
        for head in &self.heads {
            let mut settings = head_settings(head);
            // The head injects its lane and fills these options in (`AFC_extruder.py` L327-331).
            settings["toolchanger_unit"] = json!(TOOLCHANGER_UNIT);
            settings["unit"] = json!(TOOLCHANGER_UNIT);
            settings["extruder"] = json!(head.name);
            settings["hub"] = json!(DIRECT_HUB);
            settings["standalone"] = json!(true);
            sections.push((format!("afc_extruder {}", head.name), settings));
        }
    }
}

fn head_settings(head: &Head) -> Value {
    let mut settings = json!({
        "extruder_name": head.extruder_name,
        "tool_stn": head.tool_stn,
        "tool_stn_unload": head.tool_stn_unload,
        "tool_sensor_after_extruder": 0.0,
        "tool_unload_speed": 25.0,
        "tool_load_speed": 25.0,
    });
    if let Some(pin) = head.tool_start {
        settings["pin_tool_start"] = json!(pin);
    }
    if let Some(pin) = head.tool_end {
        settings["pin_tool_end"] = json!(pin);
    }
    if let Some(buffer) = head.buffer {
        settings["buffer"] = json!(buffer);
    }
    settings
}

/// `AFC.py` L1471-1475: `check_homed` refuses without `auto_home`.
fn require_homed(homed: bool) -> Result<(), CommandError> {
    if homed { Ok(()) } else { Err(CommandError::new("Please home printer before doing a tool load")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prepped(layout: AfcLayout, spoolman: bool) -> Afc {
        let mut afc = Afc::new(layout, spoolman);
        afc.prep();
        afc
    }

    fn box_turtle() -> Afc {
        prepped(AfcLayout::BoxTurtle, true)
    }

    fn lane(afc: &Afc, name: &str) -> Value {
        afc.status()[&format!("AFC_stepper {name}")].clone()
    }

    #[test]
    fn the_box_turtle_starts_with_lane_two_in_the_toolhead() {
        let afc = box_turtle();
        let status = afc.status();

        assert_eq!(status["AFC"]["current_load"], "lane2");
        assert_eq!(status["AFC"]["units"], json!(["Box_Turtle Turtle_1"]));
        assert_eq!(lane(&afc, "lane2")["status"], "Tooled");
        assert_eq!(lane(&afc, "lane2")["spool_id"], 4);
        assert_eq!(lane(&afc, "lane4")["prep"], false);
        assert_eq!(lane(&afc, "lane4")["spool_id"], Value::Null);
        assert_eq!(status["AFC_extruder extruder"]["lane_loaded"], "lane2");
    }

    #[test]
    fn a_tool_change_moves_the_lane_in_the_toolhead() {
        let mut afc = box_turtle();

        afc.change_tool_by_map(2, true).unwrap();

        let status = afc.status();
        assert_eq!(status["AFC"]["current_load"], "lane3");
        assert_eq!(lane(&afc, "lane3")["tool_loaded"], true);
        assert_eq!(lane(&afc, "lane3")["status"], "Tooled");
        assert_eq!(lane(&afc, "lane2")["tool_loaded"], false);
        assert_eq!(lane(&afc, "lane2")["status"], "None");
        assert_eq!(afc.take_active_spool_events(), [None, Some(3)]);
    }

    #[test]
    fn a_tool_change_needs_a_homed_printer_and_a_loaded_lane() {
        let mut afc = box_turtle();

        assert_eq!(
            afc.change_tool_by_map(0, false).unwrap_err().message(),
            "Please home printer before doing a tool load"
        );
        assert!(afc.change_tool_by_map(3, true).unwrap_err().message().starts_with("Current lane not loaded"));
        assert_eq!(afc.status()["AFC"]["current_load"], "lane2");
        assert_eq!(afc.change_tool_by_map(9, true).unwrap_err().message(), "Unknown command:\"T9\"");
    }

    #[test]
    fn set_spool_temp_sets_the_nozzle_temperature_of_the_lane() {
        let mut afc = box_turtle();
        let set = |afc: &mut Afc, temp: &str| {
            afc.apply(
                AfcCommand::SetSpoolTemp { lane: Some("lane4".into()), extruder_temp: Some(temp.into()) },
                true,
                false,
            )
        };

        set(&mut afc, "0").unwrap();
        assert_eq!(lane(&afc, "lane4")["extruder_temp"], 0);
        assert!(set(&mut afc, "-5").is_err());
    }

    #[test]
    fn set_spool_id_takes_the_filament_of_the_spool_and_refuses_a_spool_of_another_lane() {
        let mut afc = box_turtle();

        afc.apply(AfcCommand::SetSpoolId { lane: Some("lane4".into()), spool_id: Some("6".into()) }, true, false)
            .unwrap();
        afc.apply(AfcCommand::SetSpoolId { lane: Some("lane1".into()), spool_id: Some("6".into()) }, true, false)
            .unwrap();

        assert_eq!(lane(&afc, "lane4")["spool_id"], 6);
        assert_eq!(lane(&afc, "lane4")["material"], "PETG");
        assert_eq!(lane(&afc, "lane4")["color"], "#00CC00");
        assert_eq!(lane(&afc, "lane1")["spool_id"], 1);
    }

    #[test]
    fn a_colour_gets_one_hash_and_a_unknown_lane_is_a_mux_error() {
        let mut afc = box_turtle();

        afc.apply(AfcCommand::SetColor { lane: Some("lane1".into()), color: Some("FF0000".into()) }, true, false)
            .unwrap();

        assert_eq!(lane(&afc, "lane1")["color"], "#FF0000");
        let error =
            afc.apply(AfcCommand::SetColor { lane: Some("lane9".into()), color: None }, true, false).unwrap_err();
        assert!(error.message().starts_with("The value 'lane9' is not valid for LANE"));
    }

    #[test]
    fn set_map_swaps_the_commands_of_two_lanes() {
        let mut afc = box_turtle();

        afc.apply(AfcCommand::SetMap { lane: Some("lane1".into()), map: Some("t1".into()) }, true, false).unwrap();

        assert_eq!(lane(&afc, "lane1")["map"], json!(["T1"]));
        assert_eq!(lane(&afc, "lane1")["current_map"], "T1");
        assert_eq!(lane(&afc, "lane2")["map"], json!(["T0"]));
        assert_eq!(afc.status()["AFC"]["maps"], json!(["T0", "T1", "T2", "T3"]));
    }

    #[test]
    fn unloading_the_toolhead_and_ejecting_a_lane() {
        let mut afc = box_turtle();

        afc.apply(AfcCommand::ToolUnload { lane: None }, true, false).unwrap();
        afc.apply(AfcCommand::LaneUnload { lane: Some("lane1".into()) }, true, false).unwrap();

        assert_eq!(afc.status()["AFC"]["current_load"], Value::Null);
        assert_eq!(afc.take_active_spool_events(), [None]);
        assert_eq!(lane(&afc, "lane1")["load"], false);
        assert_eq!(lane(&afc, "lane1")["spool_id"], Value::Null);
        assert_eq!(lane(&afc, "lane2")["load"], true);
        assert!(
            afc.apply(AfcCommand::LaneUnload { lane: Some("lane3".into()) }, true, true)
                .unwrap_err()
                .message()
                .contains("printing")
        );
    }

    #[test]
    fn the_tool_changer_moves_the_shuttle_with_the_tool_change() {
        let mut afc = prepped(AfcLayout::Toolchanger, true);
        assert_eq!(afc.shuttle_extruder(), Some("extruder1"));

        afc.change_tool_by_map(0, true).unwrap();

        let status = afc.status();
        assert_eq!(afc.shuttle_extruder(), Some("extruder"));
        assert_eq!(status["AFC"]["current_load"], "e0");
        assert_eq!(status["AFC_extruder e0"]["on_shuttle"], true);
        assert_eq!(status["AFC_extruder e1"]["on_shuttle"], false);
        assert_eq!(status["AFC_extruder e1"]["lane_loaded"], Value::Null);
        assert_eq!(status["AFC_lane e0"]["status"], "Tooled");
    }

    fn run(afc: &mut Afc, command: AfcCommand) -> Result<(), String> {
        afc.apply(command, true, false).map_err(|error| error.message().to_owned())
    }

    fn reset(lane: &str) -> AfcCommand {
        AfcCommand::LaneReset { lane: Some(lane.into()) }
    }

    #[test]
    fn an_error_shows_in_the_state_until_reset_failure() {
        let mut afc = box_turtle();

        run(&mut afc, AfcCommand::FakeError { lane: None }).unwrap();
        assert_eq!(
            (afc.status()["AFC"]["error_state"].clone(), afc.status()["AFC"]["current_state"].clone()),
            (json!(true), json!("Error"))
        );
        // Without a lane the toolhead keeps its filament.
        assert_eq!(afc.status()["AFC"]["current_load"], "lane2");

        run(&mut afc, AfcCommand::ResetFailure).unwrap();
        assert_eq!(
            (afc.status()["AFC"]["error_state"].clone(), afc.status()["AFC"]["current_state"].clone()),
            (json!(false), json!("Idle"))
        );
    }

    #[test]
    fn quiet_mode_is_switched_and_mirrored_by_its_virtual_sensor() {
        for mut afc in [box_turtle(), prepped(AfcLayout::Toolchanger, true)] {
            let quiet = |afc: &Afc| {
                let status = afc.status();
                let sensor = &status["filament_switch_sensor quiet_mode"];
                (status["AFC"]["quiet_mode"].clone(), sensor["enabled"].clone(), sensor["filament_detected"].clone())
            };
            assert_eq!(quiet(&afc), (json!(false), json!(false), json!(false)));

            run(&mut afc, AfcCommand::QuietMode { enabled: Some(true) }).unwrap();
            assert_eq!(quiet(&afc), (json!(true), json!(true), json!(true)));

            run(&mut afc, AfcCommand::QuietMode { enabled: None }).unwrap();
            assert_eq!(quiet(&afc).0, json!(true));

            run(&mut afc, AfcCommand::QuietMode { enabled: Some(false) }).unwrap();
            assert_eq!(quiet(&afc).0, json!(false));
        }
    }

    #[test]
    fn the_virtual_bypass_is_switched_and_refused_while_a_lane_is_loaded() {
        let mut afc = box_turtle();
        let bypass = |afc: &Afc| {
            let status = afc.status();
            (status["AFC"]["bypass_state"].clone(), status["filament_switch_sensor virtual_bypass"]["enabled"].clone())
        };
        assert_eq!(bypass(&afc), (json!(false), json!(false)));

        // The Box Turtle starts with lane2 loaded.
        afc.set_virtual_bypass(true);
        assert_eq!(afc.take_console(), ["!! Cannot set virtual bypass, lane2 is currently loaded."]);
        assert_eq!(bypass(&afc), (json!(false), json!(false)));

        run(&mut afc, AfcCommand::ToolUnload { lane: None }).unwrap();
        afc.set_virtual_bypass(true);
        assert_eq!(bypass(&afc), (json!(true), json!(true)));
        afc.set_virtual_bypass(false);
        assert_eq!(bypass(&afc), (json!(false), json!(false)));
    }

    fn insert(lane: &str) -> AfcCommand {
        AfcCommand::FakeInsert { lane: Some(lane.into()) }
    }

    #[test]
    fn an_empty_lane_is_filled_by_the_insert_hook() {
        let mut afc = box_turtle();
        assert_eq!(lane(&afc, "lane4")["filament_status"], "Not Ready");

        run(&mut afc, insert("lane4")).unwrap();

        let filled = lane(&afc, "lane4");
        assert_eq!(filled["prep"], true);
        assert_eq!(filled["load"], true);
        assert_eq!(filled["filament_status"], "Ready");
        assert_eq!(filled["loaded_to_hub"], true);
        assert_eq!(filled["status"], "Loaded");
        assert_eq!(filled["tool_loaded"], false);
        assert_eq!(filled["material"], DEFAULT_MATERIAL_TYPE);
        assert_eq!(filled["weight"], 1000.0);
        let sensors = afc.status();
        assert_eq!(sensors["filament_switch_sensor lane4_prep"]["filament_detected"], true);
        assert_eq!(sensors["filament_switch_sensor lane4_load"]["filament_detected"], true);
    }

    #[test]
    fn the_insert_hook_fills_the_empty_lane_of_a_tool_changer_without_a_hub() {
        let mut afc = prepped(AfcLayout::Toolchanger, false);
        run(&mut afc, insert("e3")).unwrap();
        let filled = afc.status()["AFC_lane e3"].clone();
        assert_eq!(filled["filament_status"], "Ready");
        assert_eq!(filled["status"], "Loaded");
        assert_eq!(filled["loaded_to_hub"], false);
    }

    #[test]
    fn the_insert_hook_refuses_while_printing_and_for_a_bad_lane() {
        let mut afc = box_turtle();
        let refused = afc.apply(insert("lane4"), true, true).unwrap_err();
        assert_eq!(refused.message(), "Cannot load lane4 spool while printer is actively moving or homing");
        assert_eq!(lane(&afc, "lane4")["load"], false);
        assert_eq!(lane(&afc, "lane4")["status"], "None");

        let unknown = run(&mut afc, insert("lane9")).unwrap_err();
        assert!(unknown.contains("lane9"), "{unknown}");
        assert!(run(&mut afc, AfcCommand::FakeInsert { lane: None }).is_err());
    }

    #[test]
    fn the_insert_hook_leaves_a_filled_lane_alone() {
        let mut afc = box_turtle();
        let before = lane(&afc, "lane1");
        assert_eq!(run(&mut afc, insert("lane1")), Err("FAKE_AFC_INSERT: 'lane1' already has filament".into()));
        assert_eq!(lane(&afc, "lane1"), before);
    }

    #[test]
    fn a_lane_stopped_past_the_hub_goes_back_with_afc_lane_reset() {
        let mut afc = box_turtle();
        run(&mut afc, AfcCommand::FakeError { lane: Some("lane3".into()) }).unwrap();
        let hub = |afc: &Afc| afc.status()["AFC_hub Turtle_1"]["state"].clone();
        assert_eq!(afc.status()["AFC"]["current_load"], Value::Null);
        assert_eq!(hub(&afc), true);

        // Another lane cannot clear the hub that lane3 holds.
        assert_eq!(refused_reset(&mut afc, Some("lane1")), "!! 'lane1' failed to reset to hub");
        run(&mut afc, reset("lane3")).unwrap();

        assert_eq!(hub(&afc), false);
        assert_eq!(lane(&afc, "lane3")["loaded_to_hub"], true);
        assert_eq!(lane(&afc, "lane3")["load"], true);
        assert_eq!(refused_reset(&mut afc, Some("lane3")), "!! Hub is already clear while trying to reset 'lane3'");
    }

    /// The last line of a reset that AFC refuses: the command itself ends well and closes the dialog first.
    fn refused_reset(afc: &mut Afc, lane: Option<&str>) -> String {
        afc.take_console();
        run(afc, AfcCommand::LaneReset { lane: lane.map(str::to_owned) }).unwrap();
        let mut lines = afc.take_console();
        assert_eq!(lines[0], "// action:prompt_end");
        lines.pop().unwrap()
    }

    #[test]
    fn afc_lane_reset_refuses_like_afc() {
        let mut afc = box_turtle();

        assert_eq!(
            refused_reset(&mut afc, Some("lane1")),
            "!! Toolhead is loaded with 'lane2', unload or check sensor before resetting lane"
        );
        assert_eq!(refused_reset(&mut afc, Some("lane9")), "!! 'lane9' is not a valid lane");
        assert_eq!(refused_reset(&mut afc, None), "!! No lane selected to reset, please provide a lane to reset.");
        let mut changer = prepped(AfcLayout::Toolchanger, true);
        assert_eq!(refused_reset(&mut changer, Some("e0")), "!! Hub is already clear while trying to reset 'e0'");
    }

    #[test]
    fn reset_afc_mapping_hands_the_commands_out_in_order_again() {
        let mut afc = box_turtle();
        run(&mut afc, AfcCommand::SetMap { lane: Some("lane1".into()), map: Some("T3".into()) }).unwrap();
        assert_eq!(lane(&afc, "lane4")["map"], json!(["T0"]));

        run(&mut afc, AfcCommand::ResetMapping { runout: Some("no".into()) }).unwrap();

        let maps: Vec<Value> =
            ["lane1", "lane2", "lane3", "lane4"].iter().map(|name| lane(&afc, name)["map"].clone()).collect();
        assert_eq!(maps, [json!(["T0"]), json!(["T1"]), json!(["T2"]), json!(["T3"])]);
        assert_eq!(afc.status()["AFC"]["maps"], json!(["T0", "T1", "T2", "T3"]));
        assert_eq!(afc.take_console(), ["Tool mappings reset"]);
    }

    #[test]
    fn nothing_is_mapped_until_prep_runs_after_two_seconds() {
        let mut afc = Afc::new(AfcLayout::BoxTurtle, true);
        let before = afc.status();
        assert_eq!(before["AFC"]["maps"], json!([]));
        assert_eq!(lane(&afc, "lane1")["map"], json!([]));
        assert_eq!(lane(&afc, "lane1")["current_map"], "");
        assert_eq!(afc.change_tool_by_map(0, true).unwrap_err().message(), "Unknown command:\"T0\"");

        afc.advance(1.9);
        assert_eq!(afc.status()["AFC"]["maps"], json!([]));
        afc.advance(0.2);

        let after = afc.status();
        assert_eq!(after["AFC"]["maps"], json!(["T0", "T1", "T2", "T3"]));
        assert_eq!(lane(&afc, "lane3")["map"], json!(["T2"]));
        assert_eq!(lane(&afc, "lane3")["current_map"], "T2");
    }

    #[test]
    fn a_second_prep_keeps_the_commands() {
        let mut afc = box_turtle();
        run(&mut afc, AfcCommand::SetMap { lane: Some("lane1".into()), map: Some("T3".into()) }).unwrap();

        run(&mut afc, AfcCommand::Prep).unwrap();

        assert_eq!(lane(&afc, "lane1")["map"], json!(["T3"]));
        assert_eq!(lane(&afc, "lane4")["map"], json!(["T0"]));
        assert_eq!(afc.status()["AFC"]["maps"], json!(["T0", "T1", "T2", "T3"]));
    }

    #[test]
    fn set_map_logs_what_afc_logs_for_a_bad_or_redundant_command() {
        let mut afc = box_turtle();

        run(&mut afc, AfcCommand::SetMap { lane: Some("lane1".into()), map: Some("T9".into()) }).unwrap();
        run(&mut afc, AfcCommand::SetMap { lane: Some("lane1".into()), map: Some("T0".into()) }).unwrap();

        assert_eq!(afc.take_console(), ["!! Invalid map command: T9", "T0 is already mapped to lane1"]);
        assert_eq!(lane(&afc, "lane1")["map"], json!(["T0"]));
    }

    #[test]
    fn afc_unselect_tool_docks_the_head_of_the_tool_changer_only() {
        let mut changer = prepped(AfcLayout::Toolchanger, true);
        run(&mut changer, AfcCommand::UnselectTool).unwrap();

        let status = changer.status();
        assert!((0..4).all(|head| status[&format!("AFC_extruder e{head}")]["on_shuttle"] == false));
        assert_eq!(status["AFC"]["current_load"], Value::Null);
        // The docked head keeps its filament.
        assert_eq!(status["AFC_lane e1"]["tool_loaded"], true);

        let mut afc = box_turtle();
        run(&mut afc, AfcCommand::UnselectTool).unwrap();
        assert_eq!(afc.status()["AFC"]["current_load"], "lane2");
    }

    fn set_spool(afc: &mut Afc, lane: &str, id: &str) {
        afc.apply(AfcCommand::SetSpoolId { lane: Some(lane.into()), spool_id: Some(id.into()) }, true, false).unwrap();
    }

    #[test]
    fn the_lane_in_the_toolhead_loses_weight_by_the_volume_of_the_filament_and_never_goes_below_zero() {
        let mut afc = box_turtle();
        let before = lane(&afc, "lane2")["weight"].as_f64().unwrap();

        // 1000 mm of 1.75 mm filament at 1.24 g/cm3 weigh 2.9824 g.
        afc.consume_filament(1000.0);

        let after = lane(&afc, "lane2")["weight"].as_f64().unwrap();
        assert!((before - after - 2.9824).abs() < 0.001, "lost {}", before - after);
        assert_eq!(lane(&afc, "lane1")["weight"], 812.0, "a lane outside the toolhead keeps its weight");

        afc.consume_filament(1.0e9);
        assert_eq!(lane(&afc, "lane2")["weight"], 0.0);
    }

    #[test]
    fn the_same_spool_id_on_the_same_lane_is_fetched_again_and_resets_the_weight() {
        let mut afc = box_turtle();
        afc.consume_filament(100_000.0);
        assert!(lane(&afc, "lane2")["weight"].as_f64().unwrap() < 613.1);
        afc.take_active_spool_events();

        set_spool(&mut afc, "lane2", "4");

        assert_eq!(lane(&afc, "lane2")["weight"], 613.1);
        // The lane is the one in the toolhead, so AFC makes the spool the active one again.
        assert_eq!(afc.take_active_spool_events(), [Some(4)]);
    }

    #[test]
    fn a_spool_of_another_lane_is_refused_with_a_log_error_and_no_effect() {
        let mut afc = box_turtle();

        set_spool(&mut afc, "lane4", "1");

        assert_eq!(lane(&afc, "lane4")["spool_id"], Value::Null);
        assert_eq!(afc.take_console(), ["!! SpoolId 1 already assigned to a lane, cannot assign to lane4."]);
        assert!(afc.take_active_spool_events().is_empty());
    }

    #[test]
    fn without_spoolman_the_lanes_default_to_1000_g_and_set_spool_id_does_nothing() {
        let mut afc = prepped(AfcLayout::BoxTurtle, false);

        assert_eq!(lane(&afc, "lane1")["weight"], 1000.0);
        assert_eq!(lane(&afc, "lane1")["material"], DEFAULT_MATERIAL_TYPE);
        assert_eq!(lane(&afc, "lane1")["spool_id"], Value::Null);
        assert_eq!(afc.status()["AFC"]["spoolman"], Value::Null);

        set_spool(&mut afc, "lane4", "6");
        afc.change_tool_by_map(2, true).unwrap();
        afc.consume_filament(10_000.0);

        assert_eq!(lane(&afc, "lane4")["spool_id"], Value::Null);
        assert!(lane(&afc, "lane3")["weight"].as_f64().unwrap() < 1000.0, "AFC counts its own weight");
        assert!(afc.take_active_spool_events().is_empty());
    }
}
