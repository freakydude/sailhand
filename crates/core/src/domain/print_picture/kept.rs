//! A drawing as bytes, so that it outlives the program, and back. Two of them per file: the drawing itself, whose colours
//! come only when it is developed, and its portrait, a finished picture in the colours of the file for the lists.
//!
//! Both start with a line that says which file they are of, as JSON; the drawing has a second one with its measures. A PNG
//! follows. Bytes that do not fit together are never an error, only no drawing.

use super::course::Course;
use super::filaments::{Filaments, FileSpan};
use super::frame::Extent;
use super::sheet::Sheet;
use super::whole::Whole;
use super::{Canvas, Covered, FileFacts, PictureImage, PicturePlace, PixelSize, View};
use image::codecs::png::{CompressionType, FilterType, PngDecoder, PngEncoder};
use image::{ExtendedColorType, ImageDecoder, ImageEncoder, ImageResult};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::Cursor;

/// Goes up with every change of these formats and with every change of the drawing: view, light, canvas, reading of the
/// lines. What was kept before then counts as not there.
pub const KEPT_FORMAT: u32 = 2;

/// What is worth keeping of a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Keepsake {
    pub facts: FileFacts,
    /// For [`super::PictureWork::recalled`].
    pub drawing: Vec<u8>,
    /// None while only the extent of the file is known.
    pub portrait: Option<Portrait>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Portrait {
    /// For [`portrait_image`].
    pub bytes: Vec<u8>,
    pub image: PictureImage,
}

/// What was kept of a file.
pub(super) struct Kept {
    pub extent: Extent,
    /// `None` if it was drawn for another place or not at all.
    pub whole: Option<Whole>,
}

#[derive(Serialize, Deserialize)]
struct Measures {
    extent: Extent,
    drawing: Option<Drawing>,
}

/// All of a drawing but its pixels.
#[derive(Serialize, Deserialize)]
struct Drawing {
    /// Of the picture.
    width: u32,
    height: u32,
    covered_top: u32,
    covered_right: u32,
    view: View,
    /// Of the part, in mm.
    top: f32,
    layers: u32,
    filaments: Vec<FileSpan>,
}

impl Keepsake {
    /// `None` if it cannot be packed.
    pub(super) fn of_drawing(facts: &FileFacts, extent: Extent, whole: &Whole) -> Option<Self> {
        let image = whole.portrait(&facts.tool_colours());
        let portrait = [header(facts), png(image.width, image.height, &image.pixels).ok()?].concat();
        Some(Self {
            facts: facts.clone(),
            drawing: packed(facts, extent, Some(whole))?,
            portrait: Some(Portrait { bytes: portrait, image }),
        })
    }

    pub(super) fn of_extent(facts: &FileFacts, extent: Extent) -> Option<Self> {
        Some(Self { facts: facts.clone(), drawing: packed(facts, extent, None)?, portrait: None })
    }
}

/// The portrait of exactly this file.
pub fn portrait_image(bytes: &[u8], facts: &FileFacts) -> Option<PictureImage> {
    from_png(bytes.strip_prefix(header(facts).as_slice())?, None)
}

/// `None` if the bytes are damaged or of another file.
pub(super) fn unpacked(bytes: &[u8], facts: &FileFacts, place: PicturePlace) -> Option<Kept> {
    let bytes = bytes.strip_prefix(header(facts).as_slice())?;
    let end = bytes.iter().position(|byte| *byte == b'\n')?;
    let Measures { extent, drawing } = serde_json::from_slice(&bytes[..end]).ok()?;
    let drawing = drawing.filter(|drawing| drawing.place() == place);
    let whole = match drawing {
        Some(drawing) => Some(drawing.with_pixels(&bytes[end + 1..])?),
        None => None,
    };
    Some(Kept { extent, whole })
}

fn packed(facts: &FileFacts, extent: Extent, whole: Option<&Whole>) -> Option<Vec<u8>> {
    let drawing = whole.map(Drawing::of);
    let mut bytes = header(facts);
    bytes.extend(serde_json::to_vec(&Measures { extent, drawing }).ok()?);
    bytes.push(b'\n');
    if let Some(whole) = whole {
        let canvas = &whole.sheet().canvas;
        let PixelSize { width, height } = plane_size(canvas.size());
        bytes.extend(png(width, height, &canvas.planes()).ok()?);
    }
    Some(bytes)
}

impl Drawing {
    fn of(whole: &Whole) -> Self {
        let sheet = whole.sheet();
        let PicturePlace { size, covered } = whole.place;
        Self {
            width: size.width,
            height: size.height,
            covered_top: covered.top,
            covered_right: covered.right,
            view: sheet.view(),
            top: sheet.height(),
            layers: whole.layers,
            filaments: whole.filaments().file_spans(),
        }
    }

    fn place(&self) -> PicturePlace {
        PicturePlace {
            size: PixelSize { width: self.width, height: self.height },
            covered: Covered { top: self.covered_top, right: self.covered_right },
        }
    }

    fn with_pixels(self, bytes: &[u8]) -> Option<Whole> {
        let place = self.place();
        let size = place.size;
        let planes = from_png(bytes, Some(plane_size(size.oversampled())))?.pixels;
        let filaments = Filaments::from_file_spans(&self.filaments);
        let canvas = Canvas::from_planes(size, &planes, filaments.shown().count())?;
        let sheet = Sheet::finished(canvas, self.view, self.top);
        Some(Whole::restored(place, Course::plain(filaments), sheet, self.layers))
    }
}

/// Of the image that holds the [`Canvas::planes`].
fn plane_size(canvas: PixelSize) -> PixelSize {
    PixelSize { width: canvas.width * 2, height: canvas.height }
}

/// Compared as text: a number read back may differ in its last digit.
fn header(facts: &FileFacts) -> Vec<u8> {
    let FileFacts { filename, size, modified, dialect, height, layer_height, filament_diameter, filament_colors: _ } =
        facts;
    let mut line = json!({
        "sailhand_picture": KEPT_FORMAT,
        "file": filename,
        "size": size,
        "modified": modified,
        "dialect": format!("{dialect:?}"),
        "height": height,
        "layer_height": layer_height,
        "filament_diameter": filament_diameter,
    })
    .to_string()
    .into_bytes();
    line.push(b'\n');
    line
}

fn png(width: u32, height: u32, pixels: &[u8]) -> ImageResult<Vec<u8>> {
    let mut bytes = Vec::new();
    let encoder = PngEncoder::new_with_quality(&mut bytes, CompressionType::Default, FilterType::Adaptive);
    encoder.write_image(pixels, width, height, ExtendedColorType::Rgba8)?;
    Ok(bytes)
}

/// `size`: the only one that is right.
fn from_png(bytes: &[u8], size: Option<PixelSize>) -> Option<PictureImage> {
    let decoder = PngDecoder::new(Cursor::new(bytes)).ok()?;
    let (width, height) = decoder.dimensions();
    if size.is_some_and(|size| size != PixelSize { width, height }) || decoder.color_type() != image::ColorType::Rgba8 {
        return None;
    }
    let mut pixels = vec![0; usize::try_from(decoder.total_bytes()).ok()?];
    decoder.read_image(&mut pixels).ok()?;
    Some(PictureImage { width, height, pixels })
}
