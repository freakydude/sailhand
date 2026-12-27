//! The picture of the whole part: before the print all of it, after the print what was printed.

use super::course::Course;
use super::develop::{Accents, develop};
use super::frame::{Extent, Frame};
use super::plate::Backdrop;
use super::sheet::{Sheet, Stroke};
use super::source::{HeldLayer, Reading, Source};
use super::{Failure, FileFacts, Outcome, PictureImage, PixelSize};
use crate::sources::klipper::Bed;

/// The finished drawing, kept so that it can be shown again after the print.
pub(super) struct Whole {
    pub size: PixelSize,
    course: Course,
    bed: Option<Bed>,
    sheet: Sheet,
    pub layers: u32,
    /// It looks different from the picture handed out last.
    pub is_new: bool,
}

impl Whole {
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

    #[cfg(test)]
    pub fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    pub fn picture(&mut self) -> PictureImage {
        self.is_new = false;
        let backdrop = self.bed.map(|bed| Backdrop::new(self.sheet.plate(bed), self.size));
        develop(
            &self.sheet.canvas,
            &self.course.filaments,
            Accents { backdrop: backdrop.as_ref(), ..Accents::default() },
        )
    }
}

/// Reads the file once and draws it on the way. Where its size is not known, the first round only measures; there is
/// never a third.
pub(super) struct WholePass {
    facts: FileFacts,
    pub size: PixelSize,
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
    pub fn new(facts: FileFacts, size: PixelSize, course: Course, extent: Option<&Extent>) -> Self {
        Self {
            source: Source::new(facts.clone()),
            facts,
            size,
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
            self.sheet = self.frame.map(|frame| Sheet::new(&frame, self.size));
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
            Some(sheet) => Outcome::Ready(Whole {
                size: self.size,
                course: self.course.clone(),
                bed: None,
                sheet,
                layers: self.source.layers(),
                is_new: true,
            }),
            None => {
                *self = Self::new(self.facts.clone(), self.size, self.course.clone(), Some(&extent));
                Outcome::Worked
            }
        }
    }
}

fn whole_frame(extent: &Extent) -> Option<Frame> {
    Some(Frame::whole(extent.area()?, extent.height))
}
