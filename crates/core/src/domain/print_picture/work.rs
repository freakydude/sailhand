//! Decides what to load and draw next, without network and clock: the caller brings the order, the state of the print
//! and the blocks of the file, and gets the finished pictures.

use super::course::Course;
use super::frame::Extent;
use super::kept::{self, Keepsake};
use super::live::LivePass;
use super::source::Source;
use super::whole::{Whole, WholePass};
use super::{
    AheadFile, BlockWanted, FileFacts, Outcome, PictureImage, PictureOrder, PicturePlace, PrintMoment, PrintPicture,
    ToolColour,
};
use crate::sources::klipper::{Bed, PrintState};

/// What [`PictureWork::step`] asks for or did.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// The facts of this file are needed: answer with [`PictureWork::facts`]. Asked once per file.
    Facts(String),
    /// What was kept of this file is needed: answer with [`PictureWork::recalled`] before the next step. Asked once per
    /// file and place, before its first block.
    Recall(FileFacts),
    /// This is worth keeping for the next time the file comes up. Packing it takes longer than any other step.
    Keep(Box<Keepsake>),
    /// This block is needed: answer with [`PictureWork::block`]. Asked once per block.
    Load(BlockWanted),
    /// The newest picture; `None` if there is no own one (any more), then the slicer's counts.
    Show(Option<PrintPicture>),
    /// The whole part is read and drawn; its picture follows.
    Drawn {
        /// Size of the file.
        bytes: u64,
        layers: u32,
    },
    /// There is more to do.
    Worked,
    /// Nothing to do before one of the other methods brings something new.
    Idle,
}

/// What [`PictureWork::recalled`] could use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recalled {
    Nothing,
    /// The file need not be measured any more, but still be drawn.
    Extent,
    Drawing,
    /// Nobody will be able to use it.
    Damaged,
}

/// What the picture is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Subject {
    Nothing,
    /// The whole part before the print.
    Prepared,
    /// The print as it runs, or as it was stopped.
    Print,
    /// What was printed.
    Finished,
    /// Stopped, but nobody knows where.
    LostPrint,
    /// The whole part of a file the lists want a picture of; it is not shown, only kept.
    Ahead,
}

/// One print of a file, from when this program first saw it.
struct Run {
    /// The last one while it was printing; at the stop Klipper forgets the position.
    moment: PrintMoment,
    state: PrintState,
    has_ended: bool,
    course: Course,
    /// A picture with printed lines was shown: they keep their colours from now on.
    is_settled: bool,
}

impl Run {
    fn new(moment: PrintMoment, tool_colours: &[ToolColour]) -> Self {
        let mut course = Course::new(tool_colours);
        // Nobody saw when they were excluded.
        course.exclude(&moment.excluded, 0);
        Self { state: moment.state, has_ended: !is_active(moment.state), moment, course, is_settled: false }
    }

    fn goes_on_with(&self, moment: &PrintMoment) -> bool {
        !self.has_ended && self.moment.filename == moment.filename && self.moment.file_position <= moment.file_position
    }

    fn follow(&mut self, moment: PrintMoment) {
        self.course.exclude(&moment.excluded, offset_of(moment.file_position));
        self.state = moment.state;
        self.moment = moment;
    }

    fn end(&mut self, state: PrintState) {
        self.state = state;
        self.has_ended |= state != PrintState::Standby;
    }

    fn set_filaments(&mut self, tool_colours: &[ToolColour]) {
        if !self.is_settled {
            self.course.replace_known_filaments(tool_colours);
        } else if !self.has_ended {
            self.course.change_filaments(tool_colours, offset_of(self.moment.file_position));
        }
    }
}

/// The file the picture is about, with what is known about it.
struct File {
    name: String,
    answer: Answer,
    /// Of all its lines, once they were read.
    extent: Option<Extent>,
    is_extent_kept: bool,
    /// The place of the drawing asked for last.
    recalled_for: Option<PicturePlace>,
    has_failed: bool,
}

enum Answer {
    NotAsked,
    Awaited,
    /// Moonraker has not read the file yet, or it is gone.
    Missing,
    Known(FileFacts),
}

impl File {
    fn new(name: &str, answer: Answer) -> Self {
        Self {
            name: name.to_owned(),
            answer,
            extent: None,
            is_extent_kept: false,
            recalled_for: None,
            has_failed: false,
        }
    }
}

enum Pass {
    Whole(Box<WholePass>),
    Live(Box<LivePass>),
}

impl Pass {
    fn source(&mut self) -> &mut Source {
        match self {
            Self::Whole(pass) => pass.source(),
            Self::Live(pass) => pass.source(),
        }
    }
}

/// The picture outside.
struct Shown {
    filename: String,
    is_whole: bool,
}

pub struct PictureWork {
    /// The caller answers [`Step::Recall`] and [`Step::Keep`].
    has_archive: bool,
    order: Option<PictureOrder>,
    run: Option<Run>,
    /// The prepared file has no history.
    prepared: Course,
    /// Of [`PictureOrder::ahead`]: those that are kept or cannot be drawn.
    done_ahead: Vec<AheadFile>,
    file: Option<File>,
    whole: Option<Whole>,
    pass: Option<Pass>,
    shown: Option<Shown>,
    /// The caller knows that there is no picture of the current file.
    is_none_told: bool,
}

impl Default for PictureWork {
    fn default() -> Self {
        Self::new()
    }
}

impl PictureWork {
    pub fn new() -> Self {
        Self {
            has_archive: false,
            order: None,
            run: None,
            prepared: Course::new(&[]),
            done_ahead: Vec::new(),
            file: None,
            whole: None,
            pass: None,
            shown: None,
            is_none_told: false,
        }
    }

    /// Of a caller that keeps drawings.
    pub fn with_archive() -> Self {
        Self { has_archive: true, ..Self::new() }
    }

    /// `None`: no picture is wanted.
    pub fn order(&mut self, order: Option<PictureOrder>) {
        if let Some(order) = &order {
            self.prepared.replace_filaments(&order.tool_colours);
            if let Some(run) = &mut self.run {
                run.set_filaments(&order.tool_colours);
            }
        }
        self.done_ahead.retain(|done| order.as_ref().is_some_and(|order| order.ahead.contains(done)));
        self.order = order;
    }

    pub fn moment(&mut self, moment: PrintMoment) {
        let is_same_file = self.run.as_ref().is_some_and(|run| run.moment.filename == moment.filename);
        match &mut self.run {
            Some(run) if is_active(moment.state) && run.goes_on_with(&moment) => run.follow(moment),
            // On standby Klipper names no file.
            Some(run) if !is_active(moment.state) && (is_same_file || moment.filename.is_empty()) => {
                run.end(moment.state);
            }
            _ => {
                let colours = self.order.as_ref().map_or_default(|order| order.tool_colours.as_slice());
                let is_job = !moment.filename.is_empty() && moment.state != PrintState::Standby;
                self.run = is_job.then(|| Run::new(moment, colours));
                // That of another run; the one of a prepared file goes on.
                self.pass.take_if(|pass| matches!(pass, Pass::Live(_)));
            }
        }
    }

    /// `None`: Moonraker has no facts of the file (yet). Call it again when they change.
    pub fn facts(&mut self, filename: &str, facts: Option<FileFacts>) {
        let Some(file) = self.file.as_mut().filter(|file| file.name == filename) else { return };
        let is_known = match (&file.answer, &facts) {
            (Answer::Known(known), Some(facts)) => known == facts,
            (Answer::Missing, None) => true,
            _ => false,
        };
        if !is_known {
            *file = File::new(filename, facts.map_or(Answer::Missing, Answer::Known));
            self.forget_drawings();
            if let Some(run) = &mut self.run {
                run.course.filaments.forget_planned();
            }
        }
    }

    /// The [`Keepsake::drawing`] of the file asked for; `None` if there is none.
    pub fn recalled(&mut self, drawing: Option<&[u8]>) -> Recalled {
        let Some(file) = &mut self.file else { return Recalled::Nothing };
        let (Some(bytes), Answer::Known(facts), Some(place)) = (drawing, &file.answer, file.recalled_for) else {
            return Recalled::Nothing;
        };
        let Some(kept) = kept::unpacked(bytes, facts, place) else { return Recalled::Damaged };
        file.extent = Some(kept.extent);
        file.is_extent_kept = true;
        if kept.whole.is_none() {
            return Recalled::Extent;
        }
        self.whole = kept.whole;
        Recalled::Drawing
    }

    /// Without `data` the next [`step`](Self::step) asks for the block again; it is up to the caller to wait before.
    pub fn block(&mut self, wanted: &BlockWanted, data: Option<Vec<u8>>) {
        if let Some(pass) = &mut self.pass {
            pass.source().take(wanted, data);
        }
    }

    /// The block asked for last is still needed.
    pub fn is_waiting_for_block(&mut self) -> bool {
        self.pass.as_mut().is_some_and(|pass| pass.source().is_waiting())
    }

    /// The next piece of work, at most about 10 ms of it.
    pub fn step(&mut self) -> Step {
        let subject = self.subject();
        let (Some(name), Some(order)) = (self.subject_file(subject).map(str::to_owned), &self.order) else {
            self.file = None;
            self.forget_drawings();
            return if self.shown.is_some() { self.show_none() } else { Step::Idle };
        };
        let (place, bed, is_ahead_resting) = (order.place, order.bed, order.is_ahead_resting);
        if place.is_empty() {
            return Step::Idle;
        }
        if self.file.as_ref().is_none_or(|file| file.name != name) {
            self.file = Some(File::new(&name, Answer::NotAsked));
            self.forget_drawings();
            self.is_none_told = false;
        }
        let is_out_of_place = |shown: &Shown| shown.filename != name || subject == Subject::Ahead;
        if self.shown.as_ref().is_some_and(is_out_of_place) || subject == Subject::LostPrint {
            return self.show_none();
        }
        if subject == Subject::Ahead {
            if is_ahead_resting {
                return Step::Idle;
            }
            self.ready_whole_for_archive(place, bed);
        }
        let Some(file) = &mut self.file else { return Step::Idle };
        let facts = match &file.answer {
            Answer::NotAsked => {
                file.answer = Answer::Awaited;
                return Step::Facts(name);
            }
            Answer::Awaited => return Step::Idle,
            Answer::Missing if subject == Subject::Ahead => return self.finish_ahead(),
            Answer::Missing => return self.show_none(),
            Answer::Known(_) if file.has_failed => return self.show_none(),
            Answer::Known(facts) => facts.clone(),
        };
        // Changed just now: the facts or the order are still those of the file before.
        if subject == Subject::Ahead && self.next_ahead().is_some_and(|next| next.modified != facts.modified) {
            return Step::Idle;
        }
        let Some(file) = &mut self.file else { return Step::Idle };
        if self.has_archive {
            if file.recalled_for != Some(place) {
                file.recalled_for = Some(place);
                return Step::Recall(facts);
            }
            if let Some(keepsake) = self.keepsake(&facts, subject) {
                return Step::Keep(Box::new(keepsake));
            }
        }
        match subject {
            Subject::Print => self.step_live(facts, place, bed),
            Subject::Ahead => {
                let step = self.step_whole(facts, place, bed, subject);
                let has_failed = self.file.as_ref().is_some_and(|file| file.has_failed);
                if has_failed { self.finish_ahead() } else { step }
            }
            _ => self.step_whole(facts, place, bed, subject),
        }
    }

    /// One that was on the page may show other spools, another place or only a part of the file.
    fn ready_whole_for_archive(&mut self, place: PicturePlace, bed: Option<Bed>) {
        if self.whole.take_if(|whole| whole.place != place || !whole.follow(&self.prepared)).is_some()
            && let Some(file) = &mut self.file
        {
            file.recalled_for = None;
        }
        if let Some(whole) = &mut self.whole {
            whole.set_bed(bed);
        }
    }

    /// The next file for the lists; the one at hand is finished first.
    fn next_ahead(&self) -> Option<&AheadFile> {
        let order = self.order.as_ref().filter(|order| self.has_archive && order.bed.is_some())?;
        let is_at_hand = |next: &&AheadFile| self.file.as_ref().is_some_and(|file| file.name == next.filename);
        let mut open = order.ahead.iter().filter(|next| !self.done_ahead.contains(next));
        open.clone().find(is_at_hand).or_else(|| open.next())
    }

    fn finish_ahead(&mut self) -> Step {
        let done = self.next_ahead().cloned();
        self.done_ahead.extend(done);
        Step::Worked
    }

    /// What is known of the file and not kept yet. The picture goes first, and while the whole part is drawn its extent
    /// waits for it.
    fn keepsake(&mut self, facts: &FileFacts, subject: Subject) -> Option<Keepsake> {
        let file = self.file.as_mut()?;
        let extent = file.extent?;
        if let Some(whole) = self.whole.as_mut().filter(|whole| !whole.is_kept) {
            if whole.is_new && subject != Subject::Ahead {
                return None;
            }
            whole.is_kept = true;
            if whole.is_plain() {
                file.is_extent_kept = true;
                return Keepsake::of_drawing(facts, extent, whole);
            }
        }
        if file.is_extent_kept || matches!(self.pass, Some(Pass::Whole(_))) {
            return None;
        }
        file.is_extent_kept = true;
        Keepsake::of_extent(facts, extent)
    }

    fn subject(&self) -> Subject {
        let ended = match &self.run {
            Some(run) if is_active(run.state) => return Subject::Print,
            Some(run) => match run.state {
                PrintState::Complete => Subject::Finished,
                PrintState::Cancelled | PrintState::Error if run.moment.file_position > 0 => Subject::Print,
                PrintState::Cancelled | PrintState::Error => Subject::LostPrint,
                _ => Subject::Nothing,
            },
            None => Subject::Nothing,
        };
        let has_prepared = self.order.as_ref().is_some_and(|order| order.prepared.is_some());
        if has_prepared {
            Subject::Prepared
        } else if ended == Subject::Nothing && self.next_ahead().is_some() {
            Subject::Ahead
        } else {
            ended
        }
    }

    fn subject_file(&self, subject: Subject) -> Option<&str> {
        match subject {
            Subject::Nothing => None,
            Subject::Prepared => self.order.as_ref()?.prepared.as_deref(),
            Subject::Ahead => self.next_ahead().map(|next| next.filename.as_str()),
            _ => self.run.as_ref().map(|run| run.moment.filename.as_str()),
        }
    }

    fn step_live(&mut self, facts: FileFacts, place: PicturePlace, bed: Option<Bed>) -> Step {
        self.whole.take_if(|whole| whole.place != place);
        let (Some(run), Some(file)) = (&mut self.run, &mut self.file) else { return Step::Idle };
        let filename = facts.filename.clone();
        let pass = match self.pass.take() {
            Some(Pass::Live(pass)) if pass.place == place => pass,
            Some(Pass::Live(pass)) => Box::new(pass.moved(place)),
            _ => Box::new(LivePass::new(facts, place, file.extent.as_ref())),
        };
        let Pass::Live(pass) = self.pass.insert(Pass::Live(pass)) else { return Step::Idle };
        pass.set_bed(bed);
        match pass.step(&run.moment, &mut run.course, &mut file.extent) {
            Outcome::Ready(image) => {
                run.is_settled |= pass.has_printed();
                self.show(filename, image, false)
            }
            other => self.pass_on(other),
        }
    }

    fn step_whole(&mut self, facts: FileFacts, place: PicturePlace, bed: Option<Bed>, subject: Subject) -> Step {
        let bytes = facts.size;
        let Some(file) = &mut self.file else { return Step::Idle };
        let course = match &self.run {
            Some(run) if subject == Subject::Finished => &run.course,
            _ => &self.prepared,
        };
        self.whole.take_if(|whole| whole.place != place || !whole.follow(course));
        if let Some(whole) = &mut self.whole {
            self.pass = None;
            whole.set_bed(bed);
            if subject == Subject::Ahead {
                return self.finish_ahead();
            }
            if !whole.is_new && self.shown.as_ref().is_some_and(|shown| shown.is_whole) {
                return Step::Idle;
            }
            let image = whole.picture();
            if let Some(run) = self.run.as_mut().filter(|_| subject == Subject::Finished) {
                run.is_settled = true;
            }
            return self.show(facts.filename, image, true);
        }
        let going_on = match self.pass.take() {
            Some(Pass::Whole(mut pass)) => (pass.place == place && pass.follow(course)).then_some(pass),
            _ => None,
        };
        let pass =
            going_on.unwrap_or_else(|| Box::new(WholePass::new(facts, place, course.clone(), file.extent.as_ref())));
        let Pass::Whole(pass) = self.pass.insert(Pass::Whole(pass)) else { return Step::Idle };
        match pass.step(&mut file.extent) {
            Outcome::Ready(whole) => {
                let layers = whole.layers;
                self.whole = Some(whole);
                self.pass = None;
                Step::Drawn { bytes, layers }
            }
            other => self.pass_on(other),
        }
    }

    fn pass_on<T>(&mut self, outcome: Outcome<T>) -> Step {
        match outcome {
            Outcome::Load(wanted) => Step::Load(wanted),
            Outcome::Worked | Outcome::Ready(_) => Step::Worked,
            Outcome::Idle => Step::Idle,
            Outcome::Failed(failure) => {
                if let Some(file) = &mut self.file {
                    log::warn!("No own picture of {}: {failure}", file.name);
                    file.has_failed = true;
                }
                self.forget_drawings();
                self.show_none()
            }
        }
    }

    fn show(&mut self, filename: String, image: PictureImage, is_whole: bool) -> Step {
        self.is_none_told = false;
        self.shown = Some(Shown { filename: filename.clone(), is_whole });
        Step::Show(Some(PrintPicture { filename, image }))
    }

    /// Tells it once.
    fn show_none(&mut self) -> Step {
        self.shown = None;
        if std::mem::replace(&mut self.is_none_told, true) { Step::Idle } else { Step::Show(None) }
    }

    fn forget_drawings(&mut self) {
        self.pass = None;
        self.whole = None;
    }
}

fn is_active(state: PrintState) -> bool {
    matches!(state, PrintState::Printing | PrintState::Paused)
}

/// Lines know offsets of up to 4 GB.
fn offset_of(file_position: u64) -> u32 {
    u32::try_from(file_position).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod archive_tests;
#[cfg(test)]
mod real_files;
#[cfg(test)]
mod tests;
