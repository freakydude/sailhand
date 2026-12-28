//! The picture of the whole part: before the print all of it, after the print what was printed.

use super::course::Course;
use super::develop::{Accents, develop};
use super::filaments::Filaments;
use super::frame::{Extent, Frame};
use super::plate::Backdrop;
use super::sheet::{Sheet, Stroke};
use super::source::{HeldLayer, Reading, Source};
use super::{CHANNELS, Failure, FileFacts, Outcome, PictureImage, PicturePlace, PixelSize, ToolColour};
use crate::sources::klipper::Bed;

/// Width of a portrait by its height, at least: the bed goes on beside the part, so that the picture also fills a wide
/// tile whose part stands aside.
const PORTRAIT_ASPECT: f32 = 2.5;

/// The finished drawing, kept so that it can be shown again after the print.
pub(super) struct Whole {
    pub place: PicturePlace,
    course: Course,
    bed: Option<Bed>,
    sheet: Sheet,
    pub layers: u32,
    /// It looks different from the picture handed out last.
    pub is_new: bool,
    /// Nothing is left to be done to keep it.
    pub is_kept: bool,
}

impl Whole {
    fn new(place: PicturePlace, course: Course, sheet: Sheet, layers: u32) -> Self {
        Self { place, course, bed: None, sheet, layers, is_new: true, is_kept: false }
    }

    pub fn restored(place: PicturePlace, course: Course, sheet: Sheet, layers: u32) -> Self {
        Self { is_kept: true, ..Self::new(place, course, sheet, layers) }
    }

    /// Whether it shows all of the file, whatever happened in one print of it.
    pub fn is_plain(&self) -> bool {
        self.course.is_plain()
    }

    pub fn filaments(&self) -> &Filaments {
        &self.course.filaments
    }

    /// Takes over other colours. False if other lines are asked for; then it has to be drawn anew.
    pub fn follow(&mut self, course: &Course) -> bool {
        let fits = self.course.runs_like(course);
        if fits && self.course.replace_filaments(course.filaments.first()) {
            self.is_new = true;
        }
        fits
    }

    /// As [`super::live::LivePass::set_bed`].
    pub fn set_bed(&mut self, bed: Option<Bed>) {
        self.is_new |= self.bed != bed;
        self.bed = bed;
    }

    pub fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    pub fn picture(&mut self) -> PictureImage {
        self.is_new = false;
        self.developed(&self.course.filaments)
    }

    /// The same picture in other colours with more of the bed around it: the part in the middle of a picture so wide and
    /// so high that a square cut out of the middle has all of it.
    pub fn portrait(&self, tool_colours: &[ToolColour]) -> PictureImage {
        let mut filaments = self.course.filaments.clone();
        filaments.replace(tool_colours);
        self.widened(&self.developed(&filaments))
    }

    fn widened(&self, picture: &PictureImage) -> PictureImage {
        let PixelSize { width, height } = self.place.size;
        let free = self.place.free();
        let covered = self.place.covered;
        // Around the middle of the free room, which lies half of what is covered away from that of the picture.
        let tall = (height + covered.top).max(free.width);
        let wide = (width + covered.right).max((tall as f32 * PORTRAIT_ASPECT).ceil() as u32);
        let (left, above) = ((wide - free.width) / 2, (tall - free.height) / 2 - covered.top);
        let size = PixelSize { width: wide, height: tall };
        let row_bytes = |width: u32| width as usize * CHANNELS;
        let mut pixels = match self.bed {
            Some(bed) => Backdrop::new(self.sheet.plate(bed).moved(left, above), size).pixels,
            None => vec![0; row_bytes(wide) * tall as usize],
        };
        let middle = row_bytes(left)..row_bytes(left + width);
        let rows = pixels.chunks_exact_mut(row_bytes(wide)).skip(above as usize);
        for (row, part) in rows.zip(picture.pixels.chunks_exact(row_bytes(width))) {
            row[middle.clone()].copy_from_slice(part);
        }
        PictureImage { width: wide, height: tall, pixels }
    }

    fn developed(&self, filaments: &Filaments) -> PictureImage {
        let backdrop = self.bed.map(|bed| Backdrop::new(self.sheet.plate(bed), self.place.size));
        develop(&self.sheet.canvas, filaments, Accents { backdrop: backdrop.as_ref(), ..Accents::default() })
    }
}

/// Reads the file once and draws it on the way. Where its size is not known, the first round only measures; there is
/// never a third.
pub(super) struct WholePass {
    facts: FileFacts,
    pub place: PicturePlace,
    course: Course,
    source: Source,
    /// The frame comes from the extent of the whole file.
    is_measured: bool,
    frame: Option<Frame>,
    /// `None` while the pass only measures.
    sheet: Option<Sheet>,
    /// Being drawn, with the number of lines done.
    layer: Option<(HeldLayer, usize)>,
    /// Left out so far; the last layer of the part is drawn all the same.
    hidden: Option<HeldLayer>,
    has_begun: bool,
}

impl WholePass {
    /// `extent` of the whole file, if it was read before.
    pub fn new(facts: FileFacts, place: PicturePlace, course: Course, extent: Option<&Extent>) -> Self {
        Self {
            source: Source::new(facts.clone()),
            facts,
            place,
            course,
            is_measured: extent.is_some(),
            frame: extent.and_then(whole_frame),
            sheet: None,
            layer: None,
            hidden: None,
            has_begun: false,
        }
    }

    pub fn source(&mut self) -> &mut Source {
        &mut self.source
    }

    /// As [`Whole::follow`].
    pub fn follow(&mut self, course: &Course) -> bool {
        self.course.replace_filaments(course.filaments.first());
        self.course.runs_like(course)
    }

    /// `known` gets the extent of the file once all of it is read.
    pub fn step(&mut self, known: &mut Option<Extent>) -> Outcome<Whole> {
        if let (Some(sheet), Some((layer, done))) = (&mut self.sheet, &mut self.layer) {
            let count = layer.lines().len();
            *done = sheet.draw(layer, *done..count, Stroke::Printed, &self.source, &mut self.course);
            if *done == count {
                self.layer = None;
            }
            return Outcome::Worked;
        }
        match self.source.read() {
            Err(_) => Outcome::Failed(Failure::LayerTooLarge),
            Ok(Reading::Load(wanted)) => Outcome::Load(wanted),
            Ok(Reading::Waiting) => Outcome::Idle,
            Ok(Reading::Worked) => Outcome::Worked,
            Ok(Reading::Layer(layer)) => self.take(layer),
            Ok(Reading::End) => self.end(known),
        }
    }

    fn take(&mut self, layer: HeldLayer) -> Outcome<Whole> {
        self.course.filaments.take_planned(self.source.colour_changes());
        if !self.has_begun {
            self.has_begun = true;
            // Without the height nobody knows how much of the picture the outline may take.
            let outlined = || Frame::outlined(self.source.outlines(), Some(self.facts.height?));
            self.frame = self.frame.or_else(|| outlined().map(|frame| Frame::whole(frame.area, frame.height)));
            self.sheet = self.frame.map(|frame| Sheet::new(&frame, self.place));
        }
        if !self.frame.is_some_and(|frame| frame.holds(self.source.extent())) {
            if self.is_measured {
                return Outcome::Failed(Failure::DoesNotFit);
            }
            // The rest of the file is only measured.
            self.frame = None;
            self.sheet = None;
            self.hidden = None;
            return Outcome::Worked;
        }
        if self.sheet.as_ref().is_some_and(|sheet| sheet.hides(&layer)) {
            self.hidden = Some(layer);
        } else {
            self.hidden = None;
            self.begin(layer);
        }
        Outcome::Worked
    }

    fn begin(&mut self, layer: HeldLayer) {
        if let Some(sheet) = &mut self.sheet {
            sheet.begin(&layer);
            self.layer = Some((layer, 0));
        }
    }

    fn end(&mut self, known: &mut Option<Extent>) -> Outcome<Whole> {
        if let Some(layer) = self.hidden.take() {
            self.begin(layer);
            return Outcome::Worked;
        }
        let extent = *known.insert(*self.source.extent());
        if whole_frame(&extent).is_none() {
            return Outcome::Failed(Failure::NothingToDraw);
        }
        match self.sheet.take() {
            Some(sheet) => Outcome::Ready(Whole::new(self.place, self.course.clone(), sheet, self.source.layers())),
            None => {
                *self = Self::new(self.facts.clone(), self.place, self.course.clone(), Some(&extent));
                Outcome::Worked
            }
        }
    }
}

fn whole_frame(extent: &Extent) -> Option<Frame> {
    Some(Frame::whole(extent.area()?, extent.height))
}
