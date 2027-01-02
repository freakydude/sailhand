//! sailhand: touch UI for Klipper via Moonraker.
//!
//! Structure: `sailhand-ui` (`crates/ui/ui/*.slint`) describes the UI, [`presenter`] writes the state from
//! `sailhand-core` into it, [`actions`] forwards user input as commands.

pub use sailhand_ui::*;

mod accent;
pub mod actions;
#[cfg(target_os = "android")]
pub mod android;
mod app;
mod axes_view;
pub mod backlight_controller;
mod bed_map;
mod bed_mesh_view;
mod calibration_view;
mod chart;
mod command_name;
mod console_view;
pub mod display;
mod files_view;
mod format;
#[cfg(target_os = "linux")]
mod framebuffer;
mod history_view;
mod items;
#[cfg(not(target_os = "android"))]
mod kiosk_pointer;
mod log_export;
mod logging;
mod macro_view;
mod mmu_view;
pub mod network_controller;
mod objects_view;
pub mod presenter;
mod print_lanes;
mod print_picture_view;
pub mod printers_controller;
mod prompt_view;
mod sensors_view;
pub mod settings_controller;
mod setup_detail;
mod setup_measure;
mod setup_view;
mod spool_view;
pub mod startup;
mod status_log;
mod status_view;
mod thumbnail;
mod update_controller;
pub mod update_dialog;
mod view;
