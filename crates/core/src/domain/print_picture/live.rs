//! The picture of a running print: the finished layers, on top the current one with its printed and its planned part.

use super::course::Course;
use super::develop::{Accents, develop};
use super::frame::{Extent, Frame};
use super::plate::Backdrop;
use super::progress::{self, Front};
use super::sheet::{Sheet, Stroke};
use super::source::{HeldLayer, Reading, Source};
use super::{Failure, FileFacts, Outcome, PictureImage, PicturePlace, PrintMoment};
use crate::sources::klipper::Bed;

struct CurrentLayer {
    layer: HeldLayer,
    /// So many lines are printed.
    printed: usize,
    is_finished: bool,
    /// The view has moved to it.
    has_begun: bool,
    /// Up to here the lines are drawn as planned; those printed by then are left out.
    planned_drawn: usize,
    /// Up to here the lines are drawn as printed.
    printed_drawn: usize,
    /// Lines of excluded objects.
    left_out: usize,
}

impl CurrentLayer {
    fn new(layer: HeldLayer) -> Self {
        Self {
            layer,
            printed: 0,
            is_finished: false,
            has_begun: false,
            planned_drawn: 0,
            printed_drawn: 0,
            left_out: 0,
        }
    }

    fn count(&self) -> usize {
        self.layer.lines().len()
    }

    fn redraw(&mut self) {
        self.planned_drawn = self.printed;
        self.printed_drawn = 0;
    }
}

/// Reads the file up to one layer ahead of the print and draws it on the way. What it cannot take back from the canvas
/// makes it start over from the start of the file.
pub(super) struct LivePass {
    facts: FileFacts,
    pub place: PicturePlace,
    bed: Option<Bed>,
    /// Under the last picture.
    backdrop: Option<Backdrop>,
    source: Source,
    /// `None` until the outline is known.
    frame: Option<Frame>,
    /// `None` until the first layer is drawn, and while the pass only measures.
    sheet: Option<Sheet>,
    current: Option<CurrentLayer>,
    next: Option<HeldLayer>,
    has_ended: bool,
    /// Of the course, as far as it is taken over.
    revision: u32,
    /// Something was drawn since the last picture.
    has_changed: bool,
    /// The nozzle in the last picture, in whole canvas pixels.
    shown_nozzle: Option<[i32; 2]>,
}

impl LivePass {
    /// `extent` of the whole file, if it was read before.
    pub fn new(facts: FileFacts, place: PicturePlace, extent: Option<&Extent>) -> Self {
        Self::with_frame(facts, place, extent.and_then(Frame::live))
    }

    /// The same for another place.
    pub fn moved(&self, place: PicturePlace) -> Self {
        Self::with_frame(self.facts.clone(), place, self.frame)
    }

    fn with_frame(facts: FileFacts, place: PicturePlace, frame: Option<Frame>) -> Self {
        Self {
            source: Source::new(facts.clone()),
            facts,
            place,
            bed: None,
            backdrop: None,
            frame,
            sheet: None,
            current: None,
            next: None,
            has_ended: false,
            revision: 0,
            has_changed: false,
            shown_nozzle: None,
        }
    }

    pub fn source(&mut self) -> &mut Source {
        &mut self.source
    }

    /// The bed under the next picture; another one needs a new picture, but no new drawing.
    pub fn set_bed(&mut self, bed: Option<Bed>) {
        self.has_changed |= self.bed != bed;
        self.bed = bed;
    }

    #[cfg(test)]
    pub fn sheet(&self) -> &Sheet {
        self.sheet.as_ref().expect("nothing is drawn yet")
    }

    /// Whether a part of the print is drawn that no longer changes its colour.
    pub fn has_printed(&self) -> bool {
        self.current.as_ref().is_some_and(|current| current.printed > 0 || !current.layer.is_first())
    }

    /// `known` gets the extent of the file once all of it is read.
    pub fn step(
        &mut self,
        moment: &PrintMoment,
        course: &mut Course,
        known: &mut Option<Extent>,
    ) -> Outcome<PictureImage> {
        if self.next.is_none()
            && !self.has_ended
            && let Some(outcome) = self.read_ahead(moment, course, known)
        {
            return outcome;
        }
        let Some(current) = &mut self.current else { return Outcome::Idle };
        if !current.is_finished {
            let next = self.next.as_ref().map_or_default(HeldLayer::lines);
            match progress::front(current.layer.lines(), next, moment.file_position, moment.nozzle, current.printed) {
                Front::Current(printed) => current.printed = printed,
                Front::Next => current.is_finished = true,
            }
        }
        let is_measuring = !self.frame.is_some_and(|frame| frame.holds(self.source.extent()));
        if is_measuring {
            self.sheet = None;
            return self.go_on_measuring();
        }
        if self.take_over(course) {
            self.start_over(self.frame);
            return Outcome::Worked;
        }
        if self.draw(course) { Outcome::Worked } else { self.show(moment, course) }
    }

    /// `None` when the current layer can go on without the next one.
    fn read_ahead(
        &mut self,
        moment: &PrintMoment,
        course: &mut Course,
        known: &mut Option<Extent>,
    ) -> Option<Outcome<PictureImage>> {
        Some(match self.source.read() {
            Err(_) => Outcome::Failed(Failure::LayerTooLarge),
            Ok(Reading::Load(wanted)) => Outcome::Load(wanted),
            Ok(Reading::Worked) => Outcome::Worked,
            Ok(Reading::Waiting) => {
                let is_within = |current: &CurrentLayer| moment.file_position < u64::from(current.layer.end());
                if self.current.as_ref().is_some_and(is_within) {
                    return None;
                }
                Outcome::Idle
            }
            Ok(Reading::Layer(layer)) => {
                self.take(layer, course);
                Outcome::Worked
            }
            Ok(Reading::End) => {
                self.has_ended = true;
                *known = Some(*self.source.extent());
                if self.current.is_some() { Outcome::Worked } else { Outcome::Failed(Failure::NothingToDraw) }
            }
        })
    }

    fn take(&mut self, layer: HeldLayer, course: &mut Course) {
        course.filaments.take_planned(self.source.colour_changes());
        if self.current.is_some() {
            self.next = Some(layer);
        } else {
            self.frame = self.frame.or_else(|| Frame::outlined(self.source.outlines(), self.facts.height));
            self.current = Some(CurrentLayer::new(layer));
        }
    }

    /// The lines do not fit into the frame: reads on to where the print is, then starts over with what was measured.
    fn go_on_measuring(&mut self) -> Outcome<PictureImage> {
        if self.current.as_ref().is_some_and(|current| current.is_finished) {
            self.advance();
        } else if self.next.is_none() && !self.has_ended {
            return Outcome::Idle;
        } else {
            let extent = self.source.extent();
            let refitted = Frame::refitted(self.frame, extent).filter(|frame| frame.holds(extent));
            if refitted.is_none() {
                return Outcome::Failed(Failure::DoesNotFit);
            }
            self.start_over(refitted);
        }
        Outcome::Worked
    }

    fn start_over(&mut self, frame: Option<Frame>) {
        // Its memory first, before the new one takes the same.
        self.sheet = None;
        *self = Self { bed: self.bed, ..Self::with_frame(self.facts.clone(), self.place, frame) };
    }

    fn advance(&mut self) {
        self.current = self.next.take().map(CurrentLayer::new);
    }

    /// Other colours and exclusions for the current layer. True if planned lines of an object are drawn that will not
    /// be printed: what they cover is lost.
    fn take_over(&mut self, course: &Course) -> bool {
        if self.revision == course.revision() {
            return false;
        }
        self.revision = course.revision();
        self.has_changed = true;
        let Some(current) = self.current.as_mut().filter(|current| current.has_begun) else { return false };
        let left_out = lines_left_out(&current.layer, &self.source, course);
        if left_out > current.left_out {
            return true;
        }
        current.left_out = left_out;
        current.redraw();
        false
    }

    /// One portion of what is missing on the canvas; false if nothing is.
    fn draw(&mut self, course: &mut Course) -> bool {
        let (Some(current), Some(frame)) = (&mut self.current, &self.frame) else { return false };
        let sheet = self.sheet.get_or_insert_with(|| Sheet::new(frame, self.place));
        let count = current.count();
        if !current.has_begun {
            if current.is_finished && sheet.hides(&current.layer) {
                self.advance();
                return true;
            }
            sheet.begin(&current.layer);
            current.has_begun = true;
            current.left_out = lines_left_out(&current.layer, &self.source, course);
            current.redraw();
            self.has_changed = true;
        }
        let printed = if current.is_finished { count } else { current.printed };
        if current.planned_drawn < count && !current.is_finished {
            let range = current.planned_drawn..count;
            current.planned_drawn = sheet.draw(&current.layer, range, Stroke::Planned, &self.source, course);
        } else if current.printed_drawn < printed {
            let range = current.printed_drawn..printed;
            current.printed_drawn = sheet.draw(&current.layer, range, Stroke::Printed, &self.source, course);
        } else if current.is_finished {
            self.advance();
            return true;
        } else {
            return false;
        }
        self.has_changed = true;
        true
    }

    fn show(&mut self, moment: &PrintMoment, course: &Course) -> Outcome<PictureImage> {
        let (Some(current), Some(sheet)) = (&self.current, &self.sheet) else { return Outcome::Idle };
        let nozzle = nozzle_place(current, sheet, moment.nozzle);
        let whole_pixels = nozzle.map(|place| place.map(|side| side.round() as i32));
        if !self.has_changed && whole_pixels == self.shown_nozzle {
            return Outcome::Idle;
        }
        self.has_changed = false;
        self.shown_nozzle = whole_pixels;
        let plate = self.bed.map(|bed| sheet.plate(bed));
        if self.backdrop.as_ref().map(|backdrop| backdrop.plate) != plate {
            self.backdrop = plate.map(|plate| Backdrop::new(plate, self.place.size));
        }
        let accents = Accents {
            current_layer: Some(current.layer.mark()),
            fades_out: sheet.runs_out(),
            nozzle,
            backdrop: self.backdrop.as_ref(),
        };
        Outcome::Ready(develop(&sheet.canvas, &course.filaments, accents))
    }
}

fn lines_left_out(layer: &HeldLayer, source: &Source, course: &Course) -> usize {
    layer.lines().iter().filter(|line| course.leaves_out(source.object_name(line), line.end)).count()
}

/// On the canvas, on top of the line printed last; `None` while the nozzle is not on the part.
fn nozzle_place(current: &CurrentLayer, sheet: &Sheet, nozzle: [f32; 2]) -> Option<[f32; 2]> {
    let lines = current.layer.lines();
    let last = lines.get(current.printed.saturating_sub(1))?;
    progress::is_on_part(lines, nozzle).then(|| sheet.place(nozzle, last.z))
}
