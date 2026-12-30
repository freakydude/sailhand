//! The setup helpers (hardware check, heaters, rotation distance, resonances, load cell, probe, Z height, Eddy probe, leveling,
//! bed mesh, endstop phase, filament changer): what this printer offers as steps, which of them a print locks, and the last result of
//! each step.

/// Every variant of an enum for its `ALL`. A variant missing here does not compile (the match is not exhaustive), one
/// named twice warns: `from_key` would otherwise silently not know it.
macro_rules! all_variants {
    ($type:ident: $($variant:ident),+ $(,)?) => {{
        const _: fn($type) = |id| match id {
            $($type::$variant => {})+
        };
        [$($type::$variant),+]
    }};
}

pub mod actions;
pub mod catalog;
pub mod changer;
pub mod eddy;
pub mod endstop_phase;
pub mod hardware;
pub mod load_cell;
pub mod pending;
pub mod probe;
pub mod resonance;
pub mod results;
pub mod rotation;
pub mod run;
pub mod stored;
pub mod z_height;

pub use actions::{
    ActionId, InputId, InputKey, StepAction, StepDetail, StepInput, StepInputs, StepNote, action_key, find_action,
    mesh_profile_not_loaded, screws_level, step_detail,
};
pub use catalog::{
    Availability, Group, Helper, HelperId, Prerequisite, Step, StepId, StepKind, can_apply_z_offset, catalog,
    offers_tap_offset,
};
pub use pending::{
    DELTA_RADIUS, DRIFT_MIN_TEMP, DRIVE_CURRENT, INPUT_SHAPER_SECTION, PendingStep, TABLE_RANGE, TAP_THRESHOLD,
    TAP_Z_OFFSET, is_unnoticed, pending_steps, waiting_values,
};
pub use results::{ResultKey, ResultWatcher, SetupResults, StepResult, stored_screws};
pub use rotation::{MEASURE_SPEEDS_MM_S, Measurement, Measurements, RotationChange, step_applies};
pub use run::{RunState, StepRun, run_result, step_run};
