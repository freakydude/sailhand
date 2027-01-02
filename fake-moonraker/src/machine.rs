//! Which optional modules the simulated printer has.

/// One Happy Hare unit of a profile: a `[mmu_unit <name>]` section (`config/base/mmu_hardware.cfg` L137-155 of
/// moggieuk/Happy-Hare at 7df830f). Gates are numbered globally, in the order of the units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MmuUnitSpec {
    /// Section name and `units` entry (`mmu_unit <name>`).
    pub name: &'static str,
    /// `display_name` option.
    pub display_name: &'static str,
    /// `vendor` option; picks the unit profile (selector, bypass, buffer) like `mmu_unit.py` L105-125.
    pub vendor: &'static str,
    /// `version` option.
    pub version: &'static str,
    /// `num_gates` option.
    pub gates: usize,
    /// `extruder_name` option: the Klipper extruder the unit feeds.
    pub extruder: &'static str,
    /// `toolhead` option: the `[mmu_toolhead <name>]` section of the head the unit feeds; several units may name the
    /// same one (`mmu_unit.py` L463-473; `config/base/mmu_hardware.cfg` L154 defaults to `default`).
    pub toolhead: &'static str,
    /// `buffer` option: the `[mmu_buffer <name>]` section, shared if several units name it (`mmu_unit.py` L530-546).
    /// The installer names it after the unit (`installer/Kconfig.sync_feedback_buffer` L84).
    pub buffer: Option<&'static str>,
}

/// Two units on one extruder, as `happy-hare-units` has them (`extruder_name` defaults to `extruder`).
pub const MMU_UNITS_ONE_EXTRUDER: [MmuUnitSpec; 2] = [
    MmuUnitSpec {
        name: "ercf",
        display_name: "ERCF",
        vendor: "ERCF",
        version: "1.1sb",
        gates: 4,
        extruder: "extruder",
        toolhead: "default",
        buffer: Some("ercf"),
    },
    MmuUnitSpec {
        name: "tradrack",
        display_name: "Tradrack",
        vendor: "Tradrack",
        version: "1.0",
        gates: 4,
        extruder: "extruder",
        toolhead: "default",
        buffer: Some("tradrack"),
    },
];

/// One unit per head of a two-head tool changer (`toolchanger-mmu`).
pub const MMU_UNITS_ON_HEADS: [MmuUnitSpec; 2] = [
    MmuUnitSpec {
        name: "ercf",
        display_name: "ERCF",
        vendor: "ERCF",
        version: "1.1sb",
        gates: 4,
        extruder: "extruder",
        toolhead: "t0",
        buffer: Some("ercf"),
    },
    MmuUnitSpec {
        name: "tradrack",
        display_name: "Tradrack",
        vendor: "Tradrack",
        version: "1.0",
        gates: 4,
        extruder: "extruder1",
        toolhead: "t1",
        buffer: Some("tradrack"),
    },
];

/// One unit on the first head of a three-head tool changer (`toolchanger-mixed`); the other heads have no unit.
/// Assumption: Happy Hare allows fewer units than extruders and ties the unit to its head by `extruder_name` and
/// `toolhead` only, as the profile `toolchanger-mmu` does; the section names are those of its first unit.
pub const MMU_UNITS_FIRST_HEAD: [MmuUnitSpec; 1] = [MmuUnitSpec {
    name: "ercf",
    display_name: "ERCF",
    vendor: "ERCF",
    version: "1.1sb",
    gates: 4,
    extruder: "extruder",
    toolhead: "t0",
    buffer: Some("ercf"),
}];

/// Which filament changer of AFC (AFC-Klipper-Add-On) the printer has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfcLayout {
    /// One `AFC_BoxTurtle Turtle_1` with four lanes on `extruder`.
    BoxTurtle,
    /// A Snapmaker U1 style tool changer: `AFC_Toolchanger Tools` with four heads, each with its own lane.
    Toolchanger,
}

/// `spoolman_support` of Happy Hare's `[mmu_parameters]` (`mmu_machine_parameters.py`, `printer.mmu.spoolman_support`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpoolmanMode {
    /// Happy Hare ignores Spoolman.
    Off,
    /// Happy Hare takes the filament values of the spools of its gates.
    Readonly,
    /// Like `Readonly`, and the gate map is pushed to Spoolman.
    Push,
    /// Spoolman leads: the gate map is changed with `MMU_SPOOLMAN` only.
    Pull,
}

impl SpoolmanMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "off" => Some(Self::Off),
            "readonly" => Some(Self::Readonly),
            "push" => Some(Self::Push),
            "pull" => Some(Self::Pull),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Readonly => "readonly",
            Self::Push => "push",
            Self::Pull => "pull",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MachineProfile {
    pub quad_gantry_level: bool,
    pub chamber_heater: bool,
    pub mmu_gates: Option<usize>,
    /// Happy Hare v4 units; `mmu_gates` is then their total. `None` is one unit as the older profiles show it.
    pub mmu_units: Option<&'static [MmuUnitSpec]>,
    /// AFC instead of Happy Hare.
    pub afc: Option<AfcLayout>,
    /// Klipper `exclude_object` module with the objects of the print.
    pub exclude_object: bool,
    /// Klipper's `z_thermal_adjust` module, driven by a `temperature_combined` sensor over the extruder.
    pub z_thermal_adjust: bool,
    /// Moonraker's `spoolman` component with a few spools.
    pub spoolman: bool,
    /// `spoolman_support` of Happy Hare; only the Happy Hare profiles use it (`Push` with Moonraker's Spoolman).
    pub spoolman_mode: SpoolmanMode,
    /// The user macros `T<n>` of a `klipper-toolchanger` declare `active` and set Moonraker's active spool on a tool
    /// change (assumed user macro, as in Moonraker's docs "Setting the active spool from Klipper"). Only with Spoolman.
    pub macro_active_spool: bool,
    /// A user macro `BED_MESH_CALIBRATE` with `rename_existing: _BED_MESH_CALIBRATE`, as many Voron configs have it
    /// (assumed; the macro itself does the work of the renamed original).
    pub bed_mesh_macro: bool,
    /// Extra fans, LEDs with the led_effect plugin, a WLED strip of Moonraker, more temperature sensors and firmware
    /// retraction.
    pub devices: bool,
    /// Number of filament sensors, taken from the front of the list (`FILAMENT_SENSORS`; the profiles with Happy Hare units list the sensors of their units instead).
    pub filament_sensors: usize,
    /// The profile has the runout switch `RUNOUT_SENSOR` and nothing else (`basic`).
    pub runout_sensor: bool,
    /// A probe (`[probe]`, simulated like a BLTouch).
    pub probe: bool,
    /// `[bed_mesh]` with the profile `default`.
    pub bed_mesh: bool,
    /// `[bed_screws]` and `[screws_tilt_adjust]` with four screws, as on a bed slinger.
    pub bed_screws: bool,
    /// Tools of a `klipper-toolchanger` tool changer, each with its own extruder; 0 means no tool changer. The heads
    /// of the AFC tool changer are not counted here (see `afc`).
    pub tools: usize,
    /// `require_tool_present` of `[toolchanger]` (viesturz `toolchanger.py`): `UNSELECT_TOOL` is registered only if it
    /// is off.
    pub require_tool_present: bool,
    /// `initialize_on` of `[toolchanger]` (viesturz `toolchanger.py` Z.109-110, default `first-use`).
    pub initialize_on: InitializeOn,
    /// `error_gcode: PAUSE` of `[toolchanger]` (viesturz example `examples/dock location/fixed/toolchanger.cfg` Z.23-26
    /// at 94756df): an error of the changer pauses the print. Unset by default.
    pub error_gcode_pause: bool,
    /// The buffer of the Happy Hare machine (a proportional one as on the real device, unless a profile says otherwise).
    pub buffer: BufferKind,
    /// The probe is an Eddy current probe (`[probe_eddy_current eddy]`, as on Frank's Voron): no `PROBE_CALIBRATE`, but
    /// the setup steps of `docs/Eddy_Probe.md`.
    pub eddy: bool,
    /// The Eddy section has `tap_threshold` configured from the start (`--eddy-tap`, as on Frank's Voron).
    pub eddy_tap: bool,
    /// The Eddy probe was never set up: no `calibrate` table, no `reg_drive_current` (`--eddy-fresh`, the first setup
    /// of `docs/Eddy_Probe.md` l.361-412).
    pub eddy_fresh: bool,
    /// Z homes on an endstop of its own beside the Eddy probe, which then only measures the bed (`--eddy-z-endstop`).
    pub eddy_z_endstop: bool,
    /// An encoder on the Happy Hare machine (`mmu.encoder`, `mmu.sensors.encoder`).
    pub encoder: bool,
    /// Moonraker's `[history]` component is loaded (it is by default in a normal install; `server.history.*` exists
    /// only then).
    pub history: bool,
    /// Klipper answers `printer.gcode.help`; when off, the method is unknown (see `without_gcode_help`).
    pub gcode_help: bool,
    /// `[axis_twist_compensation]` with the X axis configured (`axis_twist.rs`).
    pub axis_twist_compensation: bool,
    /// `[resonance_tester]` with an ADXL345 (`resonances.rs`).
    pub resonance_tester: bool,
    /// A Cartesian bed slinger instead of CoreXY (`[printer] kinematics`, and the axes' stepper names).
    pub cartesian: bool,
    /// `[bltouch]` as the probe: `BLTOUCH_DEBUG`, `BLTOUCH_STORE`, a real Z endstop (`position_endstop`).
    pub bltouch: bool,
    /// `[bed_tilt]` with `points` (`bed_tilt.rs`); it excludes `[bed_mesh]`.
    pub bed_tilt: bool,
    /// `[endstop_phase stepper_z]` with a TMC driver on `stepper_z` (`endstop_phase.rs`).
    pub endstop_phase: bool,
    /// `[load_cell_probe]` instead of the Eddy probe (`load_cell.rs`).
    pub load_cell: bool,
    /// The load cell starts without `counts_per_gram` and `reference_tare_counts` (`--load-cell-fresh`).
    pub load_cell_fresh: bool,
    /// `[force_move] enable_force_move: True`: `FORCE_MOVE` and `SET_KINEMATIC_POSITION` exist.
    pub force_move: bool,
    /// `rotation_distance` of the extruders in the config (`rotation_distance.rs`).
    pub rotation_distance: f64,
    /// `max_extrude_only_distance` of `[extruder]`; Klipper's default is 50 (`extruder.py` l.169, assumed 150 on the
    /// Voron so that a 100 mm test extrusion fits).
    pub max_extrude_only_distance: f64,
    /// A round bed: `[bed_mesh]` with `mesh_radius` (`bed_mesh.py` `_init_mesh_config`) instead of a rectangle.
    pub round_bed: bool,
    /// Long names and texts on the wire (`long_names.rs`), to find where the UI overflows.
    pub long_names: bool,
}

/// Which sync-feedback buffer the Happy Hare machine has; the variant follows from the sensors in `mmu.sensors`
/// (`_get_sensor_type`, `unit/mmu_sync_feedback.py` L880-896 at c176ecc).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BufferKind {
    /// P: a proportional sensor, with the virtual compression and tension switches it derives.
    Proportional,
    /// CO: only the compression switch.
    Compression,
    /// TO: only the tension switch.
    Tension,
    /// No buffer (with an encoder, FlowGuard still runs).
    None,
}

/// When the plugin initialises itself (viesturz `klipper/extras/toolchanger.py` Z.105-110 at 94756df).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitializeOn {
    /// At the first tool selection (`select_tool`, Z.406-411); the default.
    FirstUse,
    /// When the printer homes (`_handle_home_rails_begin`, Z.210-212).
    Home,
    /// Only by `INITIALIZE_TOOLCHANGER`.
    Manual,
}

impl InitializeOn {
    /// The value as written in the config.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FirstUse => "first-use",
            Self::Home => "home",
            Self::Manual => "manual",
        }
    }
}

/// Klipper object names of the simulated filament sensors; the second reports a runout.
pub const FILAMENT_SENSORS: [&str; 2] =
    ["filament_switch_sensor toolhead_runout", "filament_motion_sensor extruder_encoder"];

/// The runout switch of the profile `basic`, named like the one on a Sidewinder (`filament_switch_sensor runout`,
/// read from a real printer on 2026-12-02): a sensor of Klipper's own, with a section of its own in the configuration.
pub const RUNOUT_SENSOR: &str = "filament_switch_sensor runout";

/// A Klipper object that is a filament sensor (`filament_switch_sensor <name>` or `filament_motion_sensor <name>`).
pub fn is_filament_sensor(object: &str) -> bool {
    object.starts_with("filament_switch_sensor ") || object.starts_with("filament_motion_sensor ")
}

impl MachineProfile {
    pub const MAX_MMU_GATES: usize = 16;
    pub const TOOLCHANGER_TOOLS: usize = 3;

    pub fn basic() -> Self {
        Self {
            quad_gantry_level: false,
            chamber_heater: false,
            mmu_gates: None,
            mmu_units: None,
            afc: None,
            exclude_object: false,
            z_thermal_adjust: false,
            spoolman: false,
            spoolman_mode: SpoolmanMode::Off,
            macro_active_spool: false,
            bed_mesh_macro: false,
            devices: false,
            filament_sensors: 0,
            runout_sensor: true,
            probe: true,
            bed_mesh: true,
            bed_screws: true,
            tools: 0,
            require_tool_present: false,
            initialize_on: InitializeOn::FirstUse,
            error_gcode_pause: false,
            buffer: BufferKind::Proportional,
            eddy: false,
            eddy_tap: false,
            eddy_fresh: false,
            eddy_z_endstop: false,
            encoder: false,
            history: true,
            gcode_help: true,
            round_bed: false,
            resonance_tester: false,
            cartesian: false,
            bltouch: false,
            bed_tilt: false,
            endstop_phase: false,
            load_cell: false,
            load_cell_fresh: false,
            force_move: false,
            rotation_distance: crate::rotation_distance::BASIC_CONFIGURED,
            max_extrude_only_distance: crate::rotation_distance::KLIPPER_MAX_EXTRUDE_ONLY_DISTANCE,
            axis_twist_compensation: false,
            long_names: false,
        }
    }

    pub fn voron() -> Self {
        Self {
            quad_gantry_level: true,
            chamber_heater: true,
            mmu_gates: None,
            mmu_units: None,
            afc: None,
            exclude_object: true,
            z_thermal_adjust: true,
            spoolman: true,
            spoolman_mode: SpoolmanMode::Off,
            macro_active_spool: false,
            bed_mesh_macro: true,
            devices: true,
            filament_sensors: 2,
            runout_sensor: false,
            probe: true,
            bed_mesh: true,
            bed_screws: false,
            tools: 0,
            require_tool_present: false,
            initialize_on: InitializeOn::FirstUse,
            error_gcode_pause: false,
            buffer: BufferKind::Proportional,
            eddy: true,
            eddy_tap: false,
            eddy_fresh: false,
            eddy_z_endstop: false,
            encoder: false,
            history: true,
            gcode_help: true,
            round_bed: false,
            resonance_tester: true,
            cartesian: false,
            bltouch: false,
            bed_tilt: false,
            endstop_phase: false,
            load_cell: false,
            load_cell_fresh: false,
            force_move: true,
            rotation_distance: crate::rotation_distance::VORON_CONFIGURED,
            max_extrude_only_distance: crate::rotation_distance::VORON_MAX_EXTRUDE_ONLY_DISTANCE,
            axis_twist_compensation: true,
            long_names: false,
        }
    }

    pub fn happy_hare(gates: usize) -> Self {
        Self {
            quad_gantry_level: true,
            chamber_heater: true,
            mmu_gates: Some(gates),
            mmu_units: None,
            afc: None,
            exclude_object: true,
            z_thermal_adjust: false,
            spoolman: true,
            spoolman_mode: SpoolmanMode::Push,
            macro_active_spool: false,
            bed_mesh_macro: false,
            devices: true,
            filament_sensors: 5,
            runout_sensor: false,
            probe: true,
            bed_mesh: true,
            bed_screws: false,
            tools: 0,
            require_tool_present: false,
            initialize_on: InitializeOn::FirstUse,
            error_gcode_pause: false,
            buffer: BufferKind::Proportional,
            eddy: false,
            eddy_tap: false,
            eddy_fresh: false,
            eddy_z_endstop: false,
            encoder: false,
            history: true,
            gcode_help: true,
            round_bed: false,
            resonance_tester: false,
            cartesian: false,
            bltouch: false,
            bed_tilt: false,
            endstop_phase: false,
            load_cell: false,
            load_cell_fresh: false,
            force_move: false,
            rotation_distance: crate::rotation_distance::VORON_CONFIGURED,
            max_extrude_only_distance: crate::rotation_distance::KLIPPER_MAX_EXTRUDE_ONLY_DISTANCE,
            axis_twist_compensation: false,
            long_names: false,
        }
    }

    /// A voron with a tool changer of three tools and no MMU.
    pub fn toolchanger() -> Self {
        Self { tools: Self::TOOLCHANGER_TOOLS, macro_active_spool: true, ..Self::voron() }
    }

    /// Like the example config of viesturz (`examples/dock location/fixed/toolchanger.cfg` Z.23-26): `initialize_on:
    /// home`, `require_tool_present: True` (so no `UNSELECT_TOOL`) and `error_gcode: PAUSE`.
    pub fn toolchanger_required() -> Self {
        Self {
            require_tool_present: true,
            initialize_on: InitializeOn::Home,
            error_gcode_pause: true,
            macro_active_spool: false,
            bed_mesh_macro: false,
            ..Self::toolchanger()
        }
    }

    /// Happy Hare v4 with two units (ERCF and Tradrack, four gates each) on the one extruder.
    pub fn happy_hare_units() -> Self {
        Self { mmu_units: Some(&MMU_UNITS_ONE_EXTRUDER), ..Self::happy_hare(8) }
    }

    /// A tool changer of two heads plus Happy Hare with one unit per head: the ERCF feeds `extruder`, the Tradrack
    /// `extruder1`.
    pub fn toolchanger_mmu() -> Self {
        Self { tools: 2, mmu_units: Some(&MMU_UNITS_ON_HEADS), ..Self::happy_hare(8) }
    }

    /// A tool changer of three heads with one Happy Hare ERCF on the first head (`extruder`, T0); T1 and T2 are fed
    /// directly. Assumption: the objects are those of `toolchanger-mmu` with the second unit and its head's
    /// `mmu_extruder` left out.
    pub fn toolchanger_mixed() -> Self {
        Self { tools: Self::TOOLCHANGER_TOOLS, mmu_units: Some(&MMU_UNITS_FIRST_HEAD), ..Self::happy_hare(4) }
    }

    /// A Cartesian bed slinger with a BLTouch: Z homes on a real endstop, `[bed_tilt]` replaces the mesh and
    /// `[endstop_phase stepper_z]` tracks the phase of the TMC driver (assumed combination of the sections).
    pub fn bltouch() -> Self {
        Self { cartesian: true, bltouch: true, bed_tilt: true, endstop_phase: true, bed_mesh: false, ..Self::basic() }
    }

    /// A Voron with a load cell probe (`[load_cell_probe]`, HX711) in place of the Eddy probe; Z homes over the probe.
    pub fn load_cell() -> Self {
        Self { load_cell: true, eddy: false, force_move: false, ..Self::voron() }
    }

    /// The load cell has never been calibrated (no `counts_per_gram`, no `reference_tare_counts`).
    pub fn with_load_cell_fresh(self) -> Result<Self, String> {
        if !self.load_cell {
            return Err("--load-cell-fresh only applies to the profile load-cell".to_owned());
        }
        Ok(Self { load_cell_fresh: true, ..self })
    }

    /// A voron with one Box Turtle of AFC.
    pub fn afc() -> Self {
        Self { afc: Some(AfcLayout::BoxTurtle), ..Self::voron() }
    }

    /// A tool changer of four heads with AFC, after the template for the Snapmaker U1.
    pub fn afc_toolchanger() -> Self {
        Self { afc: Some(AfcLayout::Toolchanger), force_move: false, ..Self::voron() }
    }

    /// Happy Hare without Moonraker's Spoolman: material and colour of the gates live in Happy Hare's gate map.
    pub fn ercf(gates: usize) -> Self {
        Self { spoolman: false, spoolman_mode: SpoolmanMode::Off, ..Self::happy_hare(gates) }
    }
}

impl MachineProfile {
    /// Moonraker without the `[history]` component: `server.history.*` is not registered (`history.py` registers
    /// its endpoints in `HistoryComponent.__init__`), so the methods are unknown and `server.info` omits `history`.
    pub fn without_history(self) -> Self {
        Self { history: false, ..self }
    }

    /// Happy Hare with another `spoolman_support`. Only the Happy Hare profiles have one, and every mode but `off`
    /// needs Moonraker's Spoolman component (Happy Hare talks to it through Moonraker), so the profile `ercf` takes
    /// `off` only.
    pub fn with_spoolman_mode(self, mode: SpoolmanMode) -> Result<Self, String> {
        if self.mmu_gates.is_none() {
            return Err("--spoolman-mode only applies to the Happy Hare profiles".to_owned());
        }
        if mode != SpoolmanMode::Off && !self.spoolman {
            return Err(format!(
                "--spoolman-mode {} needs Moonraker's Spoolman, which this profile does not have",
                mode.as_str()
            ));
        }
        Ok(Self { spoolman_mode: mode, ..self })
    }

    /// Moonraker without the `spoolman` component. Only for the profiles of AFC and of the tool changer, whose
    /// plugins then work without it (AFC counts its own `weight`); Happy Hare has `--spoolman-mode off`.
    pub fn without_spoolman(self) -> Result<Self, String> {
        if self.mmu_gates.is_some() || (self.afc.is_none() && self.tools == 0) {
            return Err(
                "--no-spoolman only applies to the profiles afc, afc-toolchanger, toolchanger and toolchanger-required"
                    .to_owned(),
            );
        }
        Ok(Self { spoolman: false, spoolman_mode: SpoolmanMode::Off, macro_active_spool: false, ..self })
    }

    /// A round bed, as on a delta: the bed mesh has a radius and only the points inside the circle are probed.
    pub fn with_round_bed(self) -> Self {
        Self { round_bed: true, ..self }
    }

    /// The Eddy probe has `tap_threshold` configured (pe l.782). Only for profiles with an Eddy probe.
    pub fn with_eddy_tap(self) -> Result<Self, String> {
        if !self.eddy {
            return Err("--eddy-tap only applies to the profile voron".to_owned());
        }
        Ok(Self { eddy_tap: true, ..self })
    }

    /// The Eddy probe has no table and no drive current in the file. Only for profiles with an Eddy probe.
    pub fn with_eddy_fresh(self) -> Result<Self, String> {
        if !self.eddy {
            return Err("--eddy-fresh only applies to the profile voron".to_owned());
        }
        Ok(Self { eddy_fresh: true, ..self })
    }

    /// Z homes on an endstop of its own. Only for profiles with an Eddy probe.
    pub fn with_eddy_z_endstop(self) -> Result<Self, String> {
        if !self.eddy {
            return Err("--eddy-z-endstop only applies to the profile voron".to_owned());
        }
        Ok(Self { eddy_z_endstop: true, ..self })
    }

    /// Whether Z homes on the probe (`probe:z_virtual_endstop`).
    pub fn probe_homes_z(&self) -> bool {
        (self.eddy && !self.eddy_z_endstop) || self.load_cell
    }

    /// Long but realistic names and texts everywhere the UI shows them (`--long-names`).
    pub fn with_long_names(self) -> Self {
        Self { long_names: true, ..self }
    }

    /// `printer.gcode.help` unknown, as Moonraker answers a method it has not registered
    /// (`common.py` `JsonRPC.process_object`: code -32601, "Method not found"). Assumption: the real cause would be
    /// a Klippy that lacks the endpoint; Moonraker's answer to the client is the same.
    pub fn without_gcode_help(self) -> Self {
        Self { gcode_help: false, ..self }
    }

    /// Happy Hare with an encoder and no buffer: FlowGuard runs on the encoder alone.
    pub fn happy_hare_encoder(gates: usize) -> Self {
        Self { buffer: BufferKind::None, encoder: true, ..Self::happy_hare(gates) }
    }

    /// Happy Hare with a buffer that has only the compression switch (CO) and an encoder.
    pub fn happy_hare_compression(gates: usize) -> Self {
        Self { buffer: BufferKind::Compression, encoder: true, ..Self::happy_hare(gates) }
    }

    /// Happy Hare with a buffer that has only the tension switch (TO), no encoder.
    pub fn happy_hare_tension(gates: usize) -> Self {
        Self { buffer: BufferKind::Tension, ..Self::happy_hare(gates) }
    }
}

impl Default for MachineProfile {
    fn default() -> Self {
        Self::voron()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_spoolman_mode_only_applies_to_happy_hare_profiles_with_spoolman() {
        assert_eq!(
            MachineProfile::happy_hare(4).with_spoolman_mode(SpoolmanMode::Pull).unwrap().spoolman_mode,
            SpoolmanMode::Pull
        );
        assert!(MachineProfile::voron().with_spoolman_mode(SpoolmanMode::Pull).is_err());
        assert!(MachineProfile::ercf(4).with_spoolman_mode(SpoolmanMode::Push).is_err());
        assert!(MachineProfile::ercf(4).with_spoolman_mode(SpoolmanMode::Off).is_ok());
        assert_eq!(MachineProfile::happy_hare(4).spoolman_mode, SpoolmanMode::Push);
        assert_eq!(MachineProfile::ercf(4).spoolman_mode, SpoolmanMode::Off);
    }

    #[test]
    fn no_spoolman_applies_to_afc_and_tool_changer_profiles_only() {
        for profile in [MachineProfile::afc(), MachineProfile::afc_toolchanger(), MachineProfile::toolchanger()] {
            assert!(!profile.without_spoolman().unwrap().spoolman);
        }
        for profile in [MachineProfile::voron(), MachineProfile::happy_hare(4), MachineProfile::toolchanger_mmu()] {
            assert!(profile.without_spoolman().is_err());
        }
    }

    #[test]
    fn spoolman_modes_parse_by_their_happy_hare_names() {
        for name in ["off", "readonly", "push", "pull"] {
            assert_eq!(SpoolmanMode::parse(name).map(SpoolmanMode::as_str), Some(name));
        }
        assert_eq!(SpoolmanMode::parse("fetch"), None);
    }
}
