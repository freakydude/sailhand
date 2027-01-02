//! The rotation distance of every filament gear, measured the same way: mark the filament, extrude, enter what is left.

mod detail;
pub mod gear;
pub mod measurements;
mod run;
mod underway;

pub use detail::{MEASURE_SPEEDS_MM_S, ROTATION_DECIMALS, ROTATION_DISTANCE_VALUE, RotationChange, step_applies};
pub(super) use detail::{result_key, rotation_detail};
pub use gear::{Gear, gears};
pub use measurements::{Correction, Measurement, Measurements, correction, standing_out};
pub(super) use run::set_result;
pub use run::{MeasuredRun, measured_run};
pub use underway::Underway;

#[cfg(test)]
mod tests;
