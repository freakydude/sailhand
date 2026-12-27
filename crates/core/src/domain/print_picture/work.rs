//! Decides what to load and draw next, without network and clock: the caller brings the order, the state of the print
//! and the blocks of the file, and gets the finished pictures.

use super::course::Course;
use super::frame::Extent;
use super::live::LivePass;
use super::source::Source;
use super::whole::{Whole, WholePass};
use super::{
    BlockWanted, FileFacts, Outcome, PictureImage, PictureOrder, PixelSize, PrintMoment, PrintPicture, ToolColour,
};
use crate::sources::klipper::{Bed, PrintState};

/// What [`PictureWork::step`] asks for or did.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// The facts of this file are needed: answer with [`PictureWork::facts`]. Asked once per file.
    Facts(String),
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
        Self { name: name.to_owned(), answer, extent: None, has_failed: false }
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
    order: Option<PictureOrder>,
    run: Option<Run>,
    /// The prepared file has no history.
    prepared: Course,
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
            order: None,
            run: None,
            prepared: Course::new(&[]),
            file: None,
            whole: None,
            pass: None,
            shown: None,
            is_none_told: false,
        }
    }

    /// `None`: no picture is wanted.
    pub fn order(&mut self, order: Option<PictureOrder>) {
        if let Some(order) = &order {
            self.prepared.replace_filaments(&order.tool_colours);
            if let Some(run) = &mut self.run {
                run.set_filaments(&order.tool_colours);
            }
        }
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
                let colours = self.order.as_ref().map(|order| order.tool_colours.as_slice()).unwrap_or_default();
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
        let (size, bed) = (order.size, order.bed);
        if size.is_empty() {
            return Step::Idle;
        }
        if self.file.as_ref().is_none_or(|file| file.name != name) {
            self.file = Some(File::new(&name, Answer::NotAsked));
            self.forget_drawings();
            self.is_none_told = false;
        }
        if self.shown.as_ref().is_some_and(|shown| shown.filename != name) || subject == Subject::LostPrint {
            return self.show_none();
        }
        let Some(file) = &mut self.file else { return Step::Idle };
        let facts = match &file.answer {
            Answer::NotAsked => {
                file.answer = Answer::Awaited;
                return Step::Facts(name);
            }
            Answer::Awaited => return Step::Idle,
            Answer::Missing => return self.show_none(),
            Answer::Known(_) if file.has_failed => return self.show_none(),
            Answer::Known(facts) => facts.clone(),
        };
        match subject {
            Subject::Print => self.step_live(facts, size, bed),
            _ => self.step_whole(facts, size, bed, subject),
        }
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
        if has_prepared { Subject::Prepared } else { ended }
    }

    fn subject_file(&self, subject: Subject) -> Option<&str> {
        match subject {
            Subject::Nothing => None,
            Subject::Prepared => self.order.as_ref()?.prepared.as_deref(),
            _ => self.run.as_ref().map(|run| run.moment.filename.as_str()),
        }
    }

    fn step_live(&mut self, facts: FileFacts, size: PixelSize, bed: Option<Bed>) -> Step {
        self.whole.take_if(|whole| whole.size != size);
        let (Some(run), Some(file)) = (&mut self.run, &mut self.file) else { return Step::Idle };
        let filename = facts.filename.clone();
        let pass = match self.pass.take() {
            Some(Pass::Live(pass)) if pass.size == size => pass,
            Some(Pass::Live(pass)) => Box::new(pass.resized(size)),
            _ => Box::new(LivePass::new(facts, size, file.extent.as_ref())),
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

    fn step_whole(&mut self, facts: FileFacts, size: PixelSize, bed: Option<Bed>, subject: Subject) -> Step {
        let bytes = facts.size;
        let Some(file) = &mut self.file else { return Step::Idle };
        let course = match &self.run {
            Some(run) if subject == Subject::Finished => &run.course,
            _ => &self.prepared,
        };
        self.whole.take_if(|whole| whole.size != size || !whole.follow(course));
        if let Some(whole) = &mut self.whole {
            self.pass = None;
            whole.set_bed(bed);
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
            Some(Pass::Whole(mut pass)) => (pass.size == size && pass.follow(course)).then_some(pass),
            _ => None,
        };
        let pass =
            going_on.unwrap_or_else(|| Box::new(WholePass::new(facts, size, course.clone(), file.extent.as_ref())));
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
mod real_files;
#[cfg(test)]
mod tests;
