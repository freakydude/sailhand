//! Cura: layers count from 0, those of the raft are negative. It writes no line height and no colour change.
//!
//! Read on 2026-12-27 in CuraEngine `main`: `src/gcode/GCodeExport.cpp` (`writeLayerComment`, `writeTypeComment`),
//! `src/LayerPlan.cpp` (`writeGCode`, the type is written again in every layer), `src/FffGcodeWriter.cpp` (raft).

use super::Mark;
use crate::sources::gcode_file::LineKind;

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
