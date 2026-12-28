//! preFlight: PrusaSlicer's comments with the number of the layer and its own name for the support interface.
//!
//! Read on 2026-12-28 in preFlight 1.5.0, under `src/luminary/`: `gcode/emit/GCode.cpp` (`change_layer`, `_extrude`,
//! `set_extruder`), `toolpath/extrusion/ExtrusionRole.cpp` (`gcode_extrusion_role_to_string`),
//! `gcode/writer/GCodeWriter.cpp` (`toolchange`: `T<n>`, also for Klipper); 1.0.0 and 1.3.0 write layers and support
//! the same way.

use super::{Mark, prusa_family};
use crate::sources::gcode_file::LineKind;

pub(super) fn read_comment(comment: &str) -> Option<Mark> {
    match comment.strip_prefix("LAYER_CHANGE:") {
        Some(_number) => Some(Mark::LayerStart { raft: false }),
        None => prusa_family::read_comment(comment, line_kind),
    }
}

fn line_kind(name: &str) -> Option<LineKind> {
    match name {
        "Support interface" => Some(LineKind::Support),
        _ => prusa_family::line_kind(name),
    }
}
