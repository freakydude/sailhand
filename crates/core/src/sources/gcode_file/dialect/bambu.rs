//! Bambu Studio's tags, which QIDI Studio writes for its Klipper printers too. The type names are OrcaSlicer's.
//!
//! Read on 2026-12-28 in QIDIStudio 02.09.02.65 and BambuStudio, default branches, `src/libslic3r/`:
//! `GCode/GCodeProcessor.cpp` (`Reserved_Tags`), `ExtrusionEntity.cpp` (`role_to_string`), `GCode.cpp`.

use super::{Mark, orca, prusa_family};
use crate::sources::gcode_file::LineKind;

pub(super) fn read_comment(comment: &str) -> Option<Mark> {
    let comment = comment.trim_ascii_end();
    if comment == " CHANGE_LAYER" {
        Some(Mark::LayerStart { raft: false })
    } else if let Some(name) = comment.strip_prefix(" FEATURE: ") {
        Some(Mark::Lines(line_kind(name)))
    } else if let Some(height) = comment.strip_prefix(" LAYER_HEIGHT: ") {
        prusa_family::height(height)
    } else {
        prusa_family::colour_change(comment.strip_prefix(" COLOR_CHANGE,T")?)
    }
}

fn line_kind(name: &str) -> Option<LineKind> {
    match name {
        "Support ironing" => Some(LineKind::Support),
        "Flush" => None,
        _ => orca::line_kind(name),
    }
}
