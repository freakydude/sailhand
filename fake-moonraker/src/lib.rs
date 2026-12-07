//! Fake-Moonraker: simulated Klipper/Moonraker for UI development and tests without a printer.

pub mod access;
pub mod afc;
pub mod axis_twist;
pub mod backend;
pub mod bed_mesh;
pub mod calibration;
pub mod devices;
pub mod eddy_drift;
pub mod eddy_probe;
pub mod files;
pub mod gcode;
pub mod happy_hare;
pub mod history;
pub mod host;
pub mod layer_pause;
pub mod long_names;
pub mod machine;
pub mod pid_tuning;
pub mod print_objects;
pub mod printer;
pub mod server;
pub mod session;
pub mod spoolman;
pub mod subscription;
pub mod tls;
pub mod wled;
