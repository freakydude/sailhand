//! The setup helpers (Z height, Eddy probe, leveling, bed mesh, heaters): what this printer offers as steps, which
//! of them a print locks, and the last result of each step.

pub mod catalog;
pub mod results;
pub mod stored;

pub use catalog::{
    Availability, Group, Helper, HelperId, Step, StepId, StepKind, TAP_Z_OFFSET, Z_OFFSET_SECTIONS, can_apply_z_offset,
    catalog, eddy_offset_pending, is_eddy_section, offers_tap_offset,
};
pub use results::{ResultKey, ResultWatcher, SetupResults, StepResult, TABLE_SHIFT, stored_screws};
