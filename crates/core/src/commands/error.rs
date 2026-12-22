//! Why a command cannot be carried out.

use thiserror::Error;

/// A command that is refused before it reaches the printer; the text is shown to people.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CommandError {
    #[error("this printer has neither quad gantry level nor Z tilt")]
    NoLeveling,
    #[error("no way to load filament: no Happy Hare and no LOAD_FILAMENT macro")]
    NoLoadWay,
    #[error("no way to unload filament: no Happy Hare and no UNLOAD_FILAMENT macro")]
    NoUnloadWay,
    #[error("this printer has no LED")]
    NoLight,
    #[error("this printer has neither a probe nor a Z endstop with position_endstop")]
    NoZCalibration,
    #[error("this printer has no Eddy current probe")]
    NoEddyProbe,
    #[error("Klipper reports no range for the X and Y axes")]
    NoAxisRange,
    #[error("this printer has no macro to pause at a layer")]
    NoLayerPause,
    #[error("layer {0} is already printing")]
    LayerPassed(u32),
    #[error("the print file reports no layers")]
    NoLayerReport,
    #[error("this printer has no MMU")]
    NoMmu,
    #[error("Happy Hare takes material, colour and temperature of this gate from Spoolman")]
    GateValuesFromSpoolman,
    #[error("Happy Hare keeps no spools at its gates (spoolman_support: off)")]
    NoGateSpools,
    #[error("the lane has no spool to take the values from")]
    NoLaneSpool,
    #[error("Happy Hare reports no EndlessSpool groups")]
    NoEndlessSpoolGroups,
    #[error("Happy Hare forms the EndlessSpool groups itself (endless_spool_auto_groups)")]
    EndlessSpoolGroupsAutomatic,
    #[error("this printer has no {0}")]
    NoTuningValue(String),
    #[error("{0} is not in the configuration")]
    TuningNotConfigured(String),
    #[error("unknown heater {0}")]
    UnknownHeater(String),
    /// `{0}` is the target as typed, `{1}` the range the heater takes.
    #[error("{0} °C is outside what the heater takes ({1})")]
    TargetOutsideRange(String, String),
    #[error("gate {0} does not exist")]
    UnknownGate(usize),
    #[error("this printer has no AFC")]
    NoAfc,
    #[error("AFC has no command to reset the tool map")]
    NoAfcResetMapping,
    #[error("AFC has no lane {0}")]
    UnknownLane(String),
    #[error("the bypass has no spool, material or ejection of its own")]
    NotForBypass,
    #[error("a direct feed has no material, temperature or ejection of its own")]
    NotForDirectFeed,
    #[error("{0} is not mounted")]
    HeadNotMounted(String),
    #[error("the printer has no head {0}")]
    UnknownHead(String),
    #[error("the tool changer of this printer has no command to drop the head")]
    NoDropCommand,
    #[error("only the heads of klipper-toolchanger extrude in their dock")]
    NoDockedExtrude,
    #[error("{0} is mounted: extrude as usual")]
    HeadMounted(String),
    /// `{0}` is the status the changer reports.
    #[error("the tool changer is not ready ({0})")]
    ChangerNotReady(String),
    #[error("{0} has no extruder")]
    NoHeadExtruder(String),
    #[error("Klipper reports no active extruder")]
    NoActiveExtruder,
    #[error("{0} is below its minimum extrusion temperature")]
    ExtruderCold(String),
    /// `{0}` is the length asked for, `{1}` the extruder, `{2}` its `max_extrude_only_distance`.
    #[error("{0} mm is more than {1} extrudes at once ({2} mm)")]
    ExtrudeTooLong(String, String, String),
    #[error("the macro T{0} declares no spool_id")]
    NoToolSpoolVariable(usize),
    /// A source or Klipper did not accept the command or a value in it; their reason.
    #[error("{0}")]
    Rejected(String),
    #[error("not possible while a print is moving the machine")]
    PrintMovesMachine,
    #[error("not possible while a print is running")]
    PrintRunning,
    #[error("not possible during a print, also when paused: the print would resume from a wrong position")]
    PrintNeedsPosition,
    #[error("connection to Moonraker closed")]
    ConnectionClosed,
    #[error("not connected to Moonraker")]
    NotConnected,
    #[error("Moonraker wants a login")]
    LoginRequired,
}

impl From<String> for CommandError {
    fn from(reason: String) -> Self {
        Self::Rejected(reason)
    }
}
