//! The picture of a print, drawn from its G-code: the part so far with the current layer on top, or the whole part.

mod canvas;
mod colours;
mod course;
mod develop;
mod filaments;
mod frame;
mod kept;
mod live;
mod plate;
mod progress;
mod sheet;
mod source;
mod tool_colours;
mod view;
mod whole;
mod work;

pub use canvas::{Canvas, Ink, Shade};
pub use colours::{Palette, UNKNOWN_FILAMENT};
pub use kept::{KEPT_FORMAT, Keepsake, Portrait, portrait_image};
pub use progress::printed;
pub use tool_colours::{ToolColour, tool_colours};
pub use view::{FlatArea, Framing, View, flat};
pub use work::{PictureWork, Recalled, Step};

use crate::color::Rgba;
use crate::sources::PrinterStatus;
use crate::sources::gcode_file::Dialect;
use crate::sources::klipper::{Bed, PrintState};

/// Size of a finished picture in pixels of the display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelSize {
    pub width: u32,
    pub height: u32,
}

/// Strips along the edges of a picture that the page covers, in pixels of the display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Covered {
    pub top: u32,
    pub right: u32,
}

/// The place a picture is drawn for. The bed fills all of it, the part stands in what the page leaves free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PicturePlace {
    pub size: PixelSize,
    pub covered: Covered,
}

impl PicturePlace {
    /// What the page leaves free, from the lower left corner of the picture.
    fn free(self) -> PixelSize {
        PixelSize {
            width: self.size.width.saturating_sub(self.covered.right),
            height: self.size.height.saturating_sub(self.covered.top),
        }
    }

    /// Nothing is left free.
    pub fn is_empty(self) -> bool {
        let PixelSize { width, height } = self.free();
        width == 0 || height == 0
    }
}

#[cfg(test)]
impl From<PixelSize> for PicturePlace {
    fn from(size: PixelSize) -> Self {
        Self { size, covered: Covered::default() }
    }
}

/// The canvas is this much larger than the picture in both directions; scaling it down smooths the edges.
const OVERSAMPLING: u32 = 2;

/// RGBA.
const CHANNELS: usize = 4;

fn to_channel(value: f32) -> u8 {
    // The cast cuts off the fraction and saturates.
    (value + 0.5) as u8
}

impl PixelSize {
    fn oversampled(self) -> Self {
        Self { width: self.width * OVERSAMPLING, height: self.height * OVERSAMPLING }
    }
}

/// What the print page wants to see.
#[derive(Debug, Clone, PartialEq)]
pub struct PictureOrder {
    pub place: PicturePlace,
    /// The file prepared for a print; the picture of a running print comes first.
    pub prepared: Option<String>,
    /// See [`tool_colours`].
    pub tool_colours: Vec<ToolColour>,
    /// Drawn under the print; without it the ground stays clear.
    pub bed: Option<Bed>,
    /// Files whose pictures the lists want, the most wanted first. Drawn only for the archive, one after the other, and
    /// only while there is neither a job nor a prepared file.
    pub ahead: Vec<AheadFile>,
    /// The lists are out of sight: what is being drawn for them rests until they are back.
    pub is_ahead_resting: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AheadFile {
    pub filename: String,
    /// Unix seconds; a file uploaded again under its name is another one.
    pub modified: f64,
}

/// The state of the print as Klipper reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct PrintMoment {
    pub state: PrintState,
    pub filename: String,
    pub file_position: u64,
    /// In mm, without Klipper's `homing_origin`.
    pub nozzle: [f32; 2],
    /// Names of the objects Klipper leaves out.
    pub excluded: Vec<String>,
}

impl PrintMoment {
    pub fn of(status: &PrinterStatus) -> Self {
        let motion = &status.motion;
        let excluded = status.print_objects.iter().filter(|object| object.excluded);
        Self {
            state: status.job.state,
            filename: status.job.filename.clone(),
            file_position: status.job.file_position,
            nozzle: [0, 1].map(|axis| (motion.live_position[axis] - motion.homing_origin[axis]) as f32),
            excluded: excluded.map(|object| object.name.clone()).collect(),
        }
    }
}

/// What Moonraker knows about a file. Another size or `modified` means another file.
#[derive(Debug, Clone, PartialEq)]
pub struct FileFacts {
    pub filename: String,
    /// In bytes.
    pub size: u64,
    pub modified: f64,
    pub dialect: Dialect,
    /// Of the part, in mm.
    pub height: Option<f32>,
    /// In mm.
    pub layer_height: Option<f32>,
    /// In mm.
    pub filament_diameter: f32,
    /// Per tool, as the slicer had them.
    pub filament_colors: Vec<Option<Rgba>>,
}

impl FileFacts {
    fn tool_colours(&self) -> Vec<ToolColour> {
        self.filament_colors.iter().map(|color| color.map_or(ToolColour::Unknown, ToolColour::Sliced)).collect()
    }

    /// The block that starts at `offset`; `None` at the end of the file.
    pub fn block_at(&self, offset: u64) -> Option<BlockWanted> {
        let rest = self.size.checked_sub(offset).filter(|rest| *rest > 0)?;
        Some(BlockWanted {
            filename: self.filename.clone(),
            modified: self.modified,
            offset,
            length: u32::try_from(rest).unwrap_or(u32::MAX).min(BLOCK_BYTES),
        })
    }
}

/// RGBA, row by row; clear where neither the print nor the bed is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictureImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintPicture {
    pub filename: String,
    pub image: PictureImage,
}

const BLOCK_BYTES: u32 = 1 << 20;

/// A part of a file to be loaded.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockWanted {
    pub filename: String,
    pub modified: f64,
    pub offset: u64,
    pub length: u32,
}

/// What one step of a pass over a file came to.
enum Outcome<T> {
    Load(BlockWanted),
    Worked,
    /// Nothing to do before something changes outside.
    Idle,
    Ready(T),
    Failed(Failure),
}

/// Why there is no own picture of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
enum Failure {
    #[error("a layer has too many lines")]
    LayerTooLarge,
    #[error("the file extrudes nothing")]
    NothingToDraw,
    /// Reading the file once more would come to the same, again and again.
    #[error("the print does not fit into the room measured for it")]
    DoesNotFit,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::ObjectStore;
    use serde_json::json;

    #[test]
    fn the_moment_leaves_out_the_gcode_offset_and_names_the_excluded_objects() {
        let mut store = ObjectStore::default();
        store.merge(&json!({
            "print_stats": { "state": "printing", "filename": "a.gcode" },
            "virtual_sdcard": { "file_position": 1234 },
            "motion_report": { "live_position": [101.5, 52.0, 5.0, 0.0] },
            "gcode_move": { "homing_origin": [1.5, 2.0, 0.1, 0.0] },
            "exclude_object": { "objects": [{ "name": "A" }, { "name": "B" }], "excluded_objects": ["B"] },
        }));

        let moment = PrintMoment::of(&PrinterStatus::from_store(&store));

        assert_eq!((moment.state, moment.filename.as_str()), (PrintState::Printing, "a.gcode"));
        assert_eq!((moment.file_position, moment.nozzle), (1234, [100.0, 50.0]));
        assert_eq!(moment.excluded, ["B"]);
    }
}
