//! SuperSlicer: PrusaSlicer's comments; tools are changed with commands. For Klipper that is `ACTIVATE_EXTRUDER`, in
//! `master_27` only with several extruders and `T<n>` with one for several materials (`GCodeWriter.cpp`, `toolchange`).
//!
//! Read on 2026-12-28: `src/libslic3r/ExtrusionEntity.cpp` (`role_to_string`) in `master`, which writes `Skirt`, and
//! `src/libslic3r/ExtrusionRole.cpp` in `master_27`, which writes `Skirt/Brim` like PrusaSlicer.

use super::{Mark, prusa_family};
use crate::sources::gcode_file::LineKind;

pub(super) fn read_comment(comment: &str) -> Option<Mark> {
    prusa_family::read_comment(comment, line_kind)
}

fn line_kind(name: &str) -> Option<LineKind> {
    match name {
        "Skirt" => Some(LineKind::Rim),
        _ => prusa_family::line_kind(name),
    }
}
