//! The G-code file of a print: read as Klipper does, block by block, into the extruded lines of one layer at a time.
//!
//! What the commands mean was read in Klipper's sources (`master`, 2026-12-27); each module names file and function.
//! Macros are skipped, because what they move is unknown.

mod command;
mod dialect;
mod motion;
mod reader;

pub use dialect::{Dialect, Mark};
pub use reader::GcodeReader;

use crate::color::Rgba;

/// Belongs to no object of `EXCLUDE_OBJECT_START`.
pub const NO_OBJECT: u16 = u16::MAX;

/// A layer with more lines ends the attempt: 4.8 MB, far above real files (8,220 in a 231 MB file).
pub const MAX_LAYER_LINES: usize = 150_000;

/// In mm. No printer reaches that far; such a number is an error in the file and would spoil the size of the picture.
const MAX_COORDINATE: f64 = 10_000.0;

/// False also for a number that is none.
fn is_within_reach(coordinate: f64) -> bool {
    coordinate.abs() <= MAX_COORDINATE
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Part,
    Support,
    /// Skirt, brim and Cura's raft.
    Rim,
}

/// One straight extruded line, in mm and in the coordinates of the toolhead without Klipper's G-code offset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub z: f32,
    pub width: f32,
    /// Offset in the file after the command, as Klipper counts `virtual_sdcard.file_position`.
    pub end: u32,
    /// See [`GcodeReader::object_name`], or [`NO_OBJECT`].
    pub object: u16,
    pub tool: u8,
    pub kind: LineKind,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    /// Counts from 1 in the order of the file.
    pub number: u32,
    /// Never empty.
    pub lines: Vec<Line>,
}

/// A change of filament the slicer planned in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColourChange {
    pub offset: u32,
    pub tool: u8,
    pub color: Rgba,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReadOptions {
    pub dialect: Dialect,
    /// In mm.
    pub filament_diameter: f32,
    /// In mm, from the metadata of the file.
    pub layer_height: Option<f32>,
}

/// A layer has more than [`MAX_LAYER_LINES`] lines; the reader gives nothing more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a layer has more than {MAX_LAYER_LINES} lines")]
pub struct LayerTooLarge;
