//! Cura: layers count from 0, those of the raft are negative. It writes no line height and no colour change.
//!
//! Read on 2026-12-28 in CuraEngine `main`: `src/gcode/GCodeExport.cpp` (`writeLayerComment`, `writeTypeComment`,
//! `startExtruder`: `T<n>`; there is no flavour for Klipper, `Marlin` is the default),
//! `src/LayerPlan.cpp` (`writeGCode`, the type is written again in every layer), `src/FffGcodeWriter.cpp` (raft).

use super::Mark;
use crate::sources::gcode_file::LineKind;
use crate::sources::gcode_file::command::Command;

pub(super) fn read_comment(comment: &str) -> Option<Mark> {
    let comment = comment.trim_ascii_end();
    if let Some(layer) = comment.strip_prefix("LAYER:") {
        return layer.parse().ok().map(|layer: i32| Mark::LayerStart { raft: layer < 0 });
    }
    let kind = match comment.strip_prefix("TYPE:")? {
        "SUPPORT" | "SUPPORT-INTERFACE" => Some(LineKind::Support),
        "SKIRT" => Some(LineKind::Rim),
        "PRIME-TOWER" => None,
        _ => Some(LineKind::Part),
    };
    Some(Mark::Lines(kind))
}

/// `writeTravel` writes `G0`, `writeExtrusion` writes `G1`. Since 5.11 a travel can also push the filament back out
/// after a retraction (`prime_during_travel_ratio`), which leaves no line.
pub(super) fn is_travel(command: &Command) -> bool {
    matches!(command.letter_and_number(), (b'G', b"0"))
}
