//! SuperSlicer: PrusaSlicer's comments; tools are changed with commands (`ACTIVATE_EXTRUDER` for Klipper).
//!
//! Read on 2026-12-27: `src/libslic3r/ExtrusionEntity.cpp` (`role_to_string`) in `master`, which writes `Skirt`, and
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
