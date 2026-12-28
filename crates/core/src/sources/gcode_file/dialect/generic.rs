//! Any slicer without a module of its own: every comment a known one writes counts, else only the commands. The forks
//! are many, and what Moonraker calls them differs, up to not at all in the versions printer makers ship.
//!
//! Read on 2026-12-28, default branches: Creality Print, Snapmaker Orca, Orca-Flashforge, Anycubic Slicer Next and
//! ElegooSlicer write OrcaSlicer's tags and type names, QIDISlicer those of PrusaSlicer, QIDI Studio those of Bambu.

use super::{Mark, bambu, cura, orca, preflight, super_slicer};
use crate::sources::gcode_file::LineKind;

/// `super_slicer` and `preflight` also know the names of PrusaSlicer.
const READERS: [fn(&str) -> Option<Mark>; 5] =
    [orca::read_comment, super_slicer::read_comment, preflight::read_comment, bambu::read_comment, cura::read_comment];

pub(super) fn read_comment(comment: &str) -> Option<Mark> {
    // Each reader takes a type it does not know for the part, so another one may know better.
    let is_vague = |mark: Mark| mark == Mark::Lines(Some(LineKind::Part));
    let marks = READERS.iter().filter_map(|read| read(comment));
    marks.reduce(|known, next| if is_vague(known) { next } else { known })
}
