//! The setup helpers (Z height, Eddy probe, leveling, bed mesh, heaters): what this printer offers as steps, which
//! of them a print locks, and the last result of each step.

pub mod catalog;
pub mod results;
pub mod stored;

pub use catalog::{
    Availability, Group, Helper, HelperId, Step, StepId, StepKind, Z_OFFSET_SECTIONS, catalog, is_eddy_section,
};
pub use results::{ResultKey, ResultWatcher, SetupResults, StepResult, stored_screws};
