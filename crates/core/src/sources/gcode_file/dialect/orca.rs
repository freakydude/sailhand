//! OrcaSlicer: PrusaSlicer's tags with its own type names. Bambu's printers get the tags of `bambu`, but they run no Klipper.
//!
//! Read on 2026-12-28 in OrcaSlicer `main` (2.5.5 writes the same), `src/libslic3r/`: `GCode/GCodeProcessor.cpp`
//! (`Reserved_Tags_compatible`), `ExtrusionEntity.cpp` (`role_to_string`), `GCodeWriter.cpp` (`toolchange_prefix`).

use super::{Mark, prusa_family};
use crate::sources::gcode_file::LineKind;

pub(super) fn read_comment(comment: &str) -> Option<Mark> {
    // With "manual filament change" the tool command is a comment.
    match comment.strip_prefix(" MANUAL_TOOL_CHANGE T") {
        Some(tool) => tool.split_ascii_whitespace().next()?.parse().ok().map(Mark::Tool),
        None => prusa_family::read_comment(comment, line_kind),
    }
}

pub(super) fn line_kind(name: &str) -> Option<LineKind> {
    match name {
        "Support" | "Support interface" | "Support transition" => Some(LineKind::Support),
        "Skirt" | "Brim" => Some(LineKind::Rim),
        "Prime tower" | "Custom" => None,
        _ => Some(LineKind::Part),
    }
}
