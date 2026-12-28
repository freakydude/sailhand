//! The comments PrusaSlicer and its forks share, and PrusaSlicer's own type names.
//!
//! Read on 2026-12-28 in PrusaSlicer `master` (3.0.0-beta1; 2.9.8 writes the same), under
//! `src/libslic3r/src/libslic3r/`: `GCode.cpp` (`change_layer`, `_extrude`, `emit_custom_gcode_per_print_z`),
//! `ExtrusionRole.cpp` (`gcode_extrusion_role_to_string`); the tags are `RESERVED_TAGS` in
//! `src/libpgcode/include/Slic3r/Biz/libpgcode/Types.hpp`. `MOVING_UNRETRACT_START`, new in 3.0, needs no mark: it
//! stands only in the wipe tower (`GCode/WipeTowerIntegration.cpp`), which is not drawn.

use super::Mark;
use crate::color::parse_hex;
use crate::sources::gcode_file::LineKind;

/// `line_kind` knows the names after `;TYPE:`, which differ between the slicers.
pub(super) fn read_comment(comment: &str, line_kind: fn(&str) -> Option<LineKind>) -> Option<Mark> {
    let comment = comment.trim_ascii_end();
    if comment == "LAYER_CHANGE" {
        Some(Mark::LayerStart { raft: false })
    } else if let Some(name) = comment.strip_prefix("TYPE:") {
        Some(Mark::Lines(line_kind(name)))
    } else if let Some(height) = comment.strip_prefix("HEIGHT:") {
        self::height(height)
    } else {
        colour_change(comment.strip_prefix("COLOR_CHANGE,T")?)
    }
}

/// In mm.
pub(super) fn height(height: &str) -> Option<Mark> {
    height.parse().ok().filter(|height: &f32| height.is_finite() && *height > 0.0).map(Mark::Height)
}

/// `<tool>,#RRGGBB`
pub(super) fn colour_change(change: &str) -> Option<Mark> {
    let (tool, color) = change.split_once(',')?;
    Some(Mark::Colour { tool: tool.parse().ok()?, color: parse_hex(color)? })
}

/// PrusaSlicer's names. `Custom` is the start and end code.
pub(super) fn line_kind(name: &str) -> Option<LineKind> {
    match name {
        "Support material" | "Support material interface" => Some(LineKind::Support),
        "Skirt/Brim" => Some(LineKind::Rim),
        "Wipe tower" | "Custom" => None,
        _ => Some(LineKind::Part),
    }
}
